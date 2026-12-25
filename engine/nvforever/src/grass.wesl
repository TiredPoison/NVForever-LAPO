// Grass (grass.rs): vertex shader for the main pass and the prepass (depth), so both see
// the same motion, and the main pass's fragment shader.
//
// Two vertex entries, one for each way grass.rs draws (its module notes), ending in the same
// code (`grass_vertex`):
//
// - Merged (no GRASS_INSTANCED): a mesh holds every plant of one type in a quarter of a
//   cell, each plant's copy of the model placed, coloured and given its normal on the CPU.
//   UV_1 holds, per vertex, the sway weight (the model's vertex alpha: 0 at the foot, more
//   towards the tips) and the height above the plant's foot (game units); the colour's alpha
//   the way to the plant's foot (`foot_of`).
// - Instanced (GRASS_INSTANCED): a chunk of up to 256 plants of one shape is drawn with a
//   shared index mesh whose one attribute names the plant within the chunk (high 16 bits)
//   and the model vertex (low 16 bits). The chunk's mesh tag is where its plants' records
//   start in `grass_plants`; the model's vertices are in `grass_proto`. The entry places the
//   model vertex as grass.rs `plant_transform` does (scaled, turned about the vertical,
//   leaned onto the slope where the type fits to it, moved to the plant's spot) and makes
//   what the merged meshes carried: the same UV_1, the colour times the plant's shade, the
//   ground's normal or (GRASS_TUFT_NORMALS, Physical lighting) the tuft's
//   (`grass_canopy_normal`, grass.rs's), and the plant's foot. A record whose scales are both
//   0 holds no plant: its vertices go outside the clip volume.
//
// Wind: a vertex moves along the wind by its sway weight × the wind's magnitude × the gust
// at its plant's foot. The gusts are the shared field's (wind_field.wesl): they cross the
// ground with the weather's wind, the same for every grass type and for the trees. The grass
// type's wave period sets only how fast the plant flutters about that, each on its own phase.
// The magnitude comes from the weather's wind speed (grass.md §5). A plant bends instead of
// stretching: however hard it blows, a vertex keeps about its distance to the foot.
//
// Distance: beyond the grass distance the plants sink into the ground, each vertex by its
// own height (so the plant flattens) and a little more, over the fade range. The game
// fades its grass out over that range; how it does so is not known (grass.md §5).
//
// Thinning (instanced): nearer than that, plants go by rank, dense ones first, each sinking in
// the same way over a stretch of distance (`thinned`). grass.rs draws a chunk with fewer
// plants only once those it leaves out are gone here.
//
// Edges (fragment, GRASS_COVERAGE: the view is multisampled): the texture's alpha is cut
// at the model's alpha-test threshold, as in the depth prepass, but texels below the
// threshold are not dropped: they cover a share of the pixel's samples, alpha / threshold
// (alpha to coverage). Strands end softly instead of in hard steps, and thin strands
// whose alpha the smaller mip levels have averaged down stay visible at a distance. The
// share is 1 wherever the prepass wrote depth, so nothing behind is wrongly hidden.
// Without multisampling the alpha is tested as before.
//
// Light (fragment): lit with the ground's normal (grass.rs), but with the ambient light
// and the sun weighted by `light` (grass.md §5).
//
// Burning (nvf_play grass_fire, docs/design/grass-fire.md): the burn map holds a byte per
// 64-unit patch of the ground, wrapping every 512 patches: 0 untouched, up to 0.5 while
// the patch burns, 0.5 to 1 once it has burnt. A plant turns black over the first half
// (its vertex colour), glows like embers while it burns (fragment), and over the second
// half sinks into the ground the way distant grass does.

import bevy_pbr::{
    render::mesh_functions,
    render::mesh_view_bindings::view,
    render::view_transformations::position_world_to_clip,
};
import bevy_render::globals::Globals;
import nvforever::wind_field::{nvf_wind_drift, nvf_wind_gust, nvf_wind_push, nvf_local_wind_offset, nvf_local_wind_bend};
// The instanced entry has its own vertex input (`GrassVertex`): Bevy's `Vertex` declares a
// position at location 0, which its bucket meshes do not have.
@if(PREPASS_PIPELINE && !GRASS_INSTANCED) import bevy_pbr::prepass::io::Vertex;
@if(PREPASS_PIPELINE) import bevy_pbr::prepass::io::VertexOutput;
@if(!PREPASS_PIPELINE && !GRASS_INSTANCED) import bevy_pbr::render::forward_io::Vertex;
@if(!PREPASS_PIPELINE) import bevy_pbr::render::forward_io::{VertexOutput, FragmentOutput};
@if(!PREPASS_PIPELINE) import bevy_pbr::render::mesh_view_bindings::globals;
@if(!PREPASS_PIPELINE) import bevy_pbr::render::pbr_fragment::pbr_input_from_standard_material;
@if(!PREPASS_PIPELINE) import bevy_pbr::render::pbr_functions::{nvf_apply_pbr_lighting, main_pass_post_lighting_processing};
@if(!PREPASS_PIPELINE && NVF_CANOPY && !NVF_FOLIAGE_SSS) import bevy_pbr::render::mesh_view_bindings::lights;
@if(!PREPASS_PIPELINE && NVF_CANOPY && !NVF_FOLIAGE_SSS) import bevy_pbr::render::mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT;
@if(!PREPASS_PIPELINE && NVF_CANOPY && !NVF_FOLIAGE_SSS) import bevy_pbr::render::shadows::fetch_directional_shadow;
// The scrub translucency's sun takes what the surface's own sun takes in the lighting loop
// (pbr_functions.wesl): the contact shadow S, then the sun visibility V = K * min(C, T)
// (sun_visibility.wesl) [design, #6075]. With Ambient occlusion on it also takes the
// occlusion pass's sun contact shadow (ssao_lighting.wesl `nvf_physical_occlusion` .z), as
// the loop's ssao_lighting/hook.rs `PHYSICAL_CONTACT_SHADOW_TEXT` gives the first light.
@if(!PREPASS_PIPELINE && NVF_CANOPY && !NVF_FOLIAGE_SSS && NVF_AMBIENT_OCCLUSION) import nvforever::ssao_lighting::nvf_physical_occlusion;
@if(!PREPASS_PIPELINE && NVF_CANOPY && !NVF_FOLIAGE_SSS && CONTACT_SHADOWS && DEPTH_PREPASS) import bevy_pbr::render::pbr_functions::calculate_contact_shadow;
@if(!PREPASS_PIPELINE && NVF_CANOPY && !NVF_FOLIAGE_SSS && CONTACT_SHADOWS && DEPTH_PREPASS) import bevy_pbr::render::mesh_view_bindings::contact_shadows_settings;
@if(!PREPASS_PIPELINE && NVF_CANOPY && !NVF_FOLIAGE_SSS && CONTACT_SHADOWS && DEPTH_PREPASS) import bevy_pbr::render::mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_CONTACT_SHADOWS_ENABLED_BIT;
@if(!PREPASS_PIPELINE && NVF_CANOPY && !NVF_FOLIAGE_SSS && NVF_SUN_VISIBILITY) import bevy_pbr::render::mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_NVF_OUTDOOR_SUN_BIT;
@if(!PREPASS_PIPELINE && NVF_CANOPY && !NVF_FOLIAGE_SSS && NVF_SUN_VISIBILITY) import nvforever::sun_visibility::nvf_sun_visibility;
@if(!PREPASS_PIPELINE && VISIBILITY_RANGE_DITHER) import bevy_pbr::render::pbr_functions::visibility_range_dither;
@if(!PREPASS_PIPELINE) import nvforever::veg_wet::{veg_wet_film, veg_wet_foliage, veg_wet_look, veg_wet_roughness, veg_wet_reflectance, veg_wet_on, VEG_WET_MARK, VEG_WET_SOLID, VEG_WET_UNOWNED, VEG_GRASS_HEIGHT, VEG_GRASS_DARKEN, VEG_GRASS_SHEEN};
@if(PREPASS_PIPELINE && MOTION_VECTOR_PREPASS) import bevy_pbr::prepass::bindings::previous_view_uniforms;
// NVForever surface buffer, the general writer's encoding (#8634).
@if(NVF_SURFACE_BUFFER && !PREPASS_PIPELINE) import nvf_assets::surface_buffer::{nvf_surface_0, nvf_surface_1, MARK_NONE, KIND_FOLIAGE};
// The prepass view bind group holds the globals at binding 1 (the main pass at 11).
@if(PREPASS_PIPELINE) @group(0) @binding(1) var<uniform> globals: Globals;

struct GrassParams {
    // xyz: wind direction (world, horizontal, unit); w: how far a vertex with sway
    // weight 1 moves (game units).
    wind: vec4<f32>,
    // x: wave angular speed (rad/s); y: distance at which the grass starts to go; z:
    // distance over which it goes; w: the shape's tuft height before the plant's scale.
    motion: vec4<f32>,
    // x: factor on the ambient light; y: factor on every other light (the sun).
    light: vec4<f32>,
    previous_wind: vec4<f32>,
    previous_motion: vec4<f32>,
    change_frame: vec4<u32>,
    // x: the shape's reach across from its foot before the plant's scale (at least 4), for
    // the instanced tuft normals; yzw unused.
    shape: vec4<f32>,
    // The stretch of wind (wind_field.rs `Segment`): the gusts' displacement and velocity.
    drift: vec4<f32>,
    // x: the weather's wind strength 0-1; y: the stretch's start (globals time); z: 1 with the
    // shared field, 0 with the waves from before it (NVF_WIND_FIELD=0).
    field: vec4<f32>,
    previous_drift: vec4<f32>,
    previous_field: vec4<f32>,
    // How plants thin out with distance (grass.rs `thinning`): x: start; y: end; z: the share
    // that stays; w: 1 on.
    thin: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> grass: GrassParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var burn_map: texture_2d<f32>;
// The vegetation's wetness map (veg_wet.rs `VegWetImage`), read with textureLoad only.
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var veg_wet_map: texture_2d<f32>;

// A record of the instanced path (grass.rs `Record`). A model vertex (`grass_proto`, grass.rs
// `proto_records`): a = (position xyz, sway weight), b = (uv, 0, 0), c = (linear colour rgb,
// 0). A plant (`grass_plants`, grass.rs `plant_record`): a = (spot in cell space xyz, shade
// factor), b = (the ground's unit normal xyz, scale across), c = (cos yaw, sin yaw, scale up,
// the plant's rank 0-1, plus 2 where it leans with the slope).
@if(GRASS_INSTANCED)
struct GrassRecord {
    a: vec4<f32>,
    b: vec4<f32>,
    c: vec4<f32>,
}

@if(GRASS_INSTANCED) @group(constants::MATERIAL_BIND_GROUP) @binding(102) var<storage, read> grass_proto: array<GrassRecord>;
@if(GRASS_INSTANCED) @group(constants::MATERIAL_BIND_GROUP) @binding(103) var<storage, read> grass_plants: array<GrassRecord>;

// The instanced path's vertex input: the bucket mesh's one attribute (grass.rs
// `ATTRIBUTE_GRASS_VERTEX`).
@if(GRASS_INSTANCED)
struct GrassVertex {
    @builtin(instance_index) instance_index: u32,
    @location(0) packed: u32,
}

// The burn map's patch size (game units) and size (patches); nvf_play grass_fire PATCH, MAP.
const BURN_PATCH: f32 = 64.0;
const BURN_MAP: i32 = 512;
// How dark burnt grass gets (a factor on its colour) [chosen].
const CHARRED: f32 = 0.05;

// A vertex's plant's foot (Bevy world space): the vertex colour's alpha holds the way
// there, game x and y packed as (x + 1024) × 2048 + (y + 1024) (grass.rs `pack_foot`).
fn foot_of(world: vec3<f32>, packed: f32) -> vec3<f32> {
    let qx = floor(packed / 2048.0);
    let qy = packed - qx * 2048.0;
    // Game (x, y) is Bevy (x, -z).
    return world + vec3<f32>(qx - 1024.0, 0.0, -(qy - 1024.0));
}

// The burn map's value at a point (Bevy world space): game (x, y) is Bevy (x, -z)
// (nvforever world.rs `bevy_to_game`).
fn burn_at(world: vec3<f32>) -> f32 {
    // (`patch` is a reserved word in WGSL.)
    let square = vec2<i32>(floor(vec2<f32>(world.x, -world.z) / BURN_PATCH));
    let t = ((square % BURN_MAP) + BURN_MAP) % BURN_MAP;
    return textureLoad(burn_map, t, 0).r;
}

// How far below the ground a plant's foot ends up once it is gone (game units).
const SINK: f32 = 24.0;
// Wave length of the wind's waves along and across the wind (game units) [chosen].
const WAVE_ALONG: f32 = 900.0;
const WAVE_ACROSS: f32 = 2300.0;

// How far a vertex may lean, as a share of its height [design].
const LEAN: f32 = 0.9;
// How much lighter a tip is in a gust and darker in a lull, at most [design]: leaning blades
// show more of their face to the sky.
const GUST_SHEEN: f32 = 0.10;

// grass_lod.rs: the width in rank over which a plant goes; grass.rs: the reference focal length.
const THIN_BAND: f32 = 0.1;
const THIN_FOCAL: f32 = 2.316;

// Whether the pass's camera is the player's: not in the shadow pass, whose view position is the
// light's. There plants neither sink nor thin with distance.
@if(PREPASS_PIPELINE && VIEW_PROJECTION_ORTHOGRAPHIC) fn from_the_player() -> bool { return false; }
@if(!PREPASS_PIPELINE || !VIEW_PROJECTION_ORTHOGRAPHIC) fn from_the_player() -> bool { return true; }

// How far a plant of rank `rank` has gone, `far` units from the viewer: 0 whole, 1 gone
// (grass_lod.rs `keep_share` and `thin`).
fn thinned(rank: f32, far: f32) -> f32 {
    if grass.thin.w < 0.5 || !from_the_player() {
        return 0.0;
    }
    let d = far / max(view.clip_from_view[1][1] / THIN_FOCAL, 1.0);
    let share = 1.0 - (1.0 - grass.thin.z) * smoothstep(grass.thin.x, grass.thin.y, d);
    return saturate((rank - share) / THIN_BAND);
}

// The gust at a plant's foot, `far` units from the viewer (0 in the shadow pass, whose camera
// is the light's).
fn gust_at(foot: vec3<f32>, drift: vec4<f32>, field: vec4<f32>, time: f32, far: f32) -> f32 {
    if field.z < 0.5 {
        return 0.5;
    }
    return nvf_wind_gust(foot.xz, nvf_wind_drift(drift, field.y, time), field.x, far);
}

// The least a plant's tip leans for a push of 1, as a share of its height: about a shrub's
// (tree.wesl `LEAN_SHRUB`) [design: the game's models give their tips from 0.12 to 0.75 of the
// wind's magnitude [observed], so the stiff ones, which stand for shrubs, hardly stirred beside
// the rest]. Vertices of a sway weight under STIFF_FULL take less of it; those of 0 stand still.
const LEAST_LEAN: f32 = 0.9;
const STIFF_FULL: f32 = 0.08;
// The height over its foot (game units) from which a vertex takes the whole of the local wind's
// push (`deform`) [design].
const LOCAL_TALL: f32 = 48.0;

// How far along the wind a vertex moves, and down with the bend. `strength` is the wind's, 0-1.
fn sway(world: vec3<f32>, foot: vec3<f32>, uv_b: vec2<f32>, wind: vec4<f32>, motion: vec4<f32>, shared_field: bool, strength: f32, gust: f32, time: f32) -> vec2<f32> {
    let t = time * motion.x;
    if !shared_field {
        let along = wind.xyz;
        let across = vec3<f32>(-along.z, 0.0, along.x);
        let phase = 6.2831853 * (dot(world, along) / WAVE_ALONG + dot(world, across) / WAVE_ACROSS);
        return vec2<f32>(wind.w * uv_b.x * (0.5 + 0.35 * sin(t - phase) + 0.15 * sin(2.31 * t - 1.7 * phase)), 0.0);
    }
    // The plant's own flutter: a phase from where it stands, later towards the tips.
    let phase = 6.2831853 * fract(dot(foot.xz, vec2<f32>(0.0731, 0.0517))) - uv_b.y * 0.05;
    let flutter = (0.4 + 1.2 * gust) * (0.07 * sin(t + phase) + 0.03 * sin(2.31 * t + 1.7 * phase));
    let least = LEAST_LEAN * uv_b.y * saturate(uv_b.x / STIFF_FULL) * nvf_wind_push(strength, gust) * (1.0 + flutter);
    let push = max(wind.w * uv_b.x * (0.10 + 0.80 * gust + flutter), least);
    let lever = max(uv_b.y, 4.0);
    let most = LEAN * lever;
    let across_by = push / sqrt(1.0 + (push / most) * (push / most));
    let drop = (lever - sqrt(max(lever * lever - across_by * across_by, 0.0))) * saturate(uv_b.y / 4.0);
    return vec2<f32>(across_by, drop);
}

// Evaluate the identical deformation at either frame's model, time and camera.
// `distance_sink` is disabled in orthographic shadow prepasses where `view.world_position`
// is the shadow cascade camera origin rather than the player camera.
@if(VERTEX_UVS_B)
fn deform(base: vec3<f32>, foot: vec3<f32>, uv_b: vec2<f32>, wind: vec4<f32>, motion: vec4<f32>, shared_field: bool, strength: f32, gust: f32, time: f32, camera: vec3<f32>, burn: f32, thin: f32, distance_sink: bool) -> vec3<f32> {
    var world = base;
    let moved = sway(world, foot, uv_b, wind, motion, shared_field, strength, gust, time);
    // The local wind (wind_field.wesl; local_wind.rs: a shot, a blast, a swing, a creature going
    // by): its push at the vertex's height over the foot, on top of the gust's lean and in a calm
    // too, by the weights the gust's least lean has (stiff feet stand; LOCAL_TALL and taller take
    // all of it), bent and not stretched. Without a source alive (the row off, too) this is one
    // uniform test and the vertex is where it was before there was any. The frame before is given
    // this frame's table: a source's own coming and going is not in the motion vectors (it lasts
    // a fraction of a second and moves a blade a few pixels).
    if globals.nvf_local_wind_info.x > 0.0 && uv_b.x > 0.0 {
        let push = nvf_local_wind_offset(globals.nvf_local_wind_info, globals.nvf_local_wind, foot + vec3<f32>(0.0, uv_b.y, 0.0));
        let weight = saturate(uv_b.x / STIFF_FULL) * saturate(uv_b.y / LOCAL_TALL);
        world += nvf_local_wind_bend(wind.xyz * moved.x - vec3<f32>(0.0, moved.y, 0.0), push.xz * weight, uv_b.y);
    } else {
        world += wind.xyz * moved.x;
        world.y -= moved.y;
    }
    let far = select(0.0, clamp((distance(camera, world) - motion.y) / motion.z, 0.0, 1.0), distance_sink);
    let gone = max(max(far, thin), saturate(burn * 2.0 - 1.0));
    world.y -= gone * (uv_b.y + SINK);
    return world;
}

// What both vertex entries share, from the vertex in the mesh's own space (the cell's game
// space, `position`) and what the mesh gives it: its normal (mesh space; read only where
// the merged meshes' normal was), uv, uv_b (sway weight, height above the foot), colour, and
// its plant's foot (Bevy world space), at which the whole plant reads the burn map, so it
// chars and sinks as one, and its rank (0 on the merged meshes: it never thins).
fn grass_vertex(
    instance_index: u32,
    position: vec3<f32>,
    normal: vec3<f32>,
    uv: vec2<f32>,
    uv_b: vec2<f32>,
    color: vec3<f32>,
    foot: vec3<f32>,
    rank: f32,
) -> VertexOutput {
    var out: VertexOutput;
    let world_from_local = mesh_functions::get_world_from_local(instance_index);
    var world = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(position, 1.0)).xyz;

    let burn = burn_at(foot);
    let distance_sink = from_the_player();
    // Plants with no sway in this vertex (feet, rigid shapes) need no gust.
    var gust = 0.5;
    @if(VERTEX_UVS_B) if uv_b.x > 0.0 {
        gust = gust_at(foot, grass.drift, grass.field, globals.time, select(0.0, distance(view.world_position.xyz, foot), distance_sink));
    }
    @if(VERTEX_UVS_B) world = deform(world, foot, uv_b, grass.wind, grass.motion, grass.field.z > 0.5, grass.field.x, gust, globals.time, view.world_position.xyz, burn, thinned(rank, distance(view.world_position.xyz, foot)), distance_sink);
    @if(VERTEX_UVS_B) out.uv_b = uv_b;

    out.world_position = vec4<f32>(world, 1.0);
    out.position = position_world_to_clip(world);
    @if(VERTEX_UVS_A) out.uv = uv;

    @if(PREPASS_PIPELINE && UNCLIPPED_DEPTH_ORTHO_EMULATION) out.unclipped_depth = out.position.z;
    @if(PREPASS_PIPELINE && UNCLIPPED_DEPTH_ORTHO_EMULATION) out.position.z = min(out.position.z, 1.0);
    @if(PREPASS_PIPELINE && NORMAL_PREPASS_OR_DEFERRED_PREPASS && VERTEX_NORMALS) out.world_normal = mesh_functions::mesh_normal_local_to_world(normal, instance_index);
    @if(PREPASS_PIPELINE && NORMAL_PREPASS_OR_DEFERRED_PREPASS && !VERTEX_NORMALS) out.world_normal = view.world_from_view[2].xyz;
    @if(PREPASS_PIPELINE && MOTION_VECTOR_PREPASS) {
        let previous_model = mesh_functions::get_previous_world_from_local(instance_index);
        var previous_world = mesh_functions::mesh_position_local_to_world(previous_model, vec4(position, 1.0)).xyz;
        @if(VERTEX_UVS_B) {
            // The view transform is rigid: its transposed rotation and translation
            // recover the previous camera position without a matrix inverse.
            let v = previous_view_uniforms.view_from_world;
            let rotation = transpose(mat3x3(v[0].xyz, v[1].xyz, v[2].xyz));
            let camera = -(rotation * v[3].xyz);
            let changed = globals.frame_count == grass.change_frame.x;
            let wind = select(grass.wind, grass.previous_wind, changed);
            let motion = select(grass.motion, grass.previous_motion, changed);
            let drift = select(grass.drift, grass.previous_drift, changed);
            let field = select(grass.field, grass.previous_field, changed);
            let previous_time_unwrapped = globals.time - globals.delta_time;
            let previous_time = select(previous_time_unwrapped, previous_time_unwrapped + 3600.0, previous_time_unwrapped < 0.0);
            var previous_gust = 0.5;
            if uv_b.x > 0.0 {
                previous_gust = gust_at(foot, drift, field, previous_time, select(0.0, distance(camera, foot), distance_sink));
            }
            previous_world = deform(previous_world, foot, uv_b, wind, motion, field.z > 0.5, field.x, previous_gust, previous_time, camera, burn, thinned(rank, distance(camera, foot)), distance_sink);
        }
        out.previous_world_position = vec4(previous_world, 1.0);
    }
    @if(!PREPASS_PIPELINE && VERTEX_NORMALS) {
        var wn = mesh_functions::mesh_normal_local_to_world(normal, instance_index);
        // Canopy shading (Physical lighting): the tuft's normal leans with the wind's push.
        @if(!PREPASS_PIPELINE && NVF_CANOPY && VERTEX_UVS_B) {
            let bend = saturate(uv_b.x * grass.wind.w / 60.0) * 0.25;
            wn = normalize(wn + grass.wind.xyz * bend);
        }
        out.world_normal = wn;
    }

    // Opaque: the merged meshes' alpha held the way to the foot.
    @if(VERTEX_COLORS) {
        var vc = color * mix(1.0, CHARRED, saturate(burn * 2.0));
        // Canopy shading: each plant's brightness and hue varied a little by its foot
        // [design, tuned by eye on #3828's branch].
        @if(!PREPASS_PIPELINE && NVF_CANOPY) {
            let h1 = fract(sin(dot(foot.xz, vec2<f32>(12.9898, 78.233))) * 43758.5453);
            let h2 = fract(sin(dot(foot.xz, vec2<f32>(39.3468, 11.135))) * 24634.6345);
            let luma_var = mix(0.86, 1.14, h1);
            let hue_var = mix(vec3<f32>(1.06, 1.01, 0.90), vec3<f32>(0.93, 1.02, 0.96), h2);
            vc *= hue_var * luma_var;
        }
        @if(!PREPASS_PIPELINE && VERTEX_UVS_B) vc *= 1.0 + GUST_SHEEN * (2.0 * gust - 1.0) * saturate(uv_b.x) * saturate(grass.field.x * 3.0);
        // Main pass: the plant's wetness (nvforever::veg_wet, read at its foot: one value for the
        // whole plant however it sways) rides in the colour's alpha, which the fragment takes out
        // and sets back to 1 before anything reads it: VEG_WET_UNOWNED where the plant does not
        // own its pixels (Advanced weather off, the frame's globals: then no texel is read; the
        // map off), else 0..1. The prepass keeps 1 (its alpha test).
        var veg_alpha = 1.0;
        @if(!PREPASS_PIPELINE) veg_alpha = VEG_WET_UNOWNED;
        @if(!PREPASS_PIPELINE) if globals.nvf_weather.x > 0.5 && veg_wet_on(veg_wet_map) {
            veg_alpha = veg_wet_foliage(veg_wet_film(veg_wet_map, foot, VEG_GRASS_HEIGHT));
        }
        out.color = vec4<f32>(vc, veg_alpha);
    }
    @if(VERTEX_OUTPUT_INSTANCE_INDEX) out.instance_index = instance_index;
    @if(VISIBILITY_RANGE_DITHER) out.visibility_range_dither = mesh_functions::get_visibility_range_dither_level(
        instance_index, world_from_local[3]);
    return out;
}

// The merged meshes: the mesh's attributes as they are.
@if(!GRASS_INSTANCED) @vertex
fn vertex(vertex: Vertex) -> VertexOutput {
    let world_from_local = mesh_functions::get_world_from_local(vertex.instance_index);
    var foot = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(vertex.position, 1.0)).xyz;
    @if(VERTEX_COLORS) foot = foot_of(foot, vertex.color.a);
    var normal = vec3<f32>(0.0, 0.0, 1.0);
    @if(PREPASS_PIPELINE && NORMAL_PREPASS_OR_DEFERRED_PREPASS && VERTEX_NORMALS) normal = vertex.normal;
    @if(!PREPASS_PIPELINE && VERTEX_NORMALS) normal = vertex.normal;
    var uv = vec2<f32>(0.0, 0.0);
    @if(VERTEX_UVS_A) uv = vertex.uv;
    var uv_b = vec2<f32>(0.0, 0.0);
    @if(VERTEX_UVS_B) uv_b = vertex.uv_b;
    var color = vec3<f32>(1.0, 1.0, 1.0);
    @if(VERTEX_COLORS) color = vertex.color.rgb;
    return grass_vertex(vertex.instance_index, vertex.position, normal, uv, uv_b, color, foot, 0.0);
}

// The rotation that takes +Z onto the unit `n`, applied to `v`: glam's
// `Quat::from_rotation_arc(Vec3::Z, n)` (grass.rs `plant_transform`), as Rodrigues' formula
// with the axis Z × n left unnormalised. Ground facing straight down (never placed) turns
// half about y.
@if(GRASS_INSTANCED)
fn lean_onto(n: vec3<f32>, v: vec3<f32>) -> vec3<f32> {
    let c = n.z;
    if c < -0.9999 {
        return vec3<f32>(-v.x, v.y, -v.z);
    }
    let a = vec3<f32>(-n.y, n.x, 0.0);
    return v * c + cross(a, v) + a * (dot(a, v) / (1.0 + c));
}

// grass.rs `grass_canopy_normal`: a tuft's normal, from the ground's at its dense root out
// to radial at the blade tips (cell space; `ground` unit).
@if(GRASS_INSTANCED && GRASS_TUFT_NORMALS)
fn grass_canopy_normal(w: vec3<f32>, foot: vec3<f32>, ground: vec3<f32>, max_h: f32, max_r: f32) -> vec3<f32> {
    let offset = w - foot;
    let height = max(dot(offset, ground), 0.0);
    let horiz = offset - ground * dot(offset, ground);
    let tip = clamp(height / max(max_h, 1.0), 0.0, 1.0);
    let rad = clamp(length(horiz) / max(max_r, 1.0), 0.0, 1.0);
    let horiz_scale = 0.55 + 0.65 * max(tip, rad * 0.7);
    let up_scale = max(0.85 - 0.30 * tip, 0.40) * max(max_r, 6.0);
    let n = horiz * horiz_scale + ground * up_scale;
    let l = length(n);
    return select(ground, n / l, l > 1e-6);
}

// The instanced plants: the plant's record and the model vertex make what the merged
// meshes held (grass.rs `merged_mesh`).
@if(GRASS_INSTANCED) @vertex
fn vertex(vertex: GrassVertex) -> VertexOutput {
    let plant = grass_plants[mesh_functions::get_tag(vertex.instance_index) + (vertex.packed >> 16u)];
    let model = grass_proto[vertex.packed & 0xffffu];
    let scale_xy = plant.b.w;
    let scale_z = plant.c.z;
    if scale_xy == 0.0 && scale_z == 0.0 {
        // No plant in this record: outside the clip volume, so its triangles are dropped.
        var out: VertexOutput;
        out.position = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        return out;
    }
    let at = plant.a.xyz;
    let world_from_local = mesh_functions::get_world_from_local(vertex.instance_index);
    let foot = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(at, 1.0)).xyz;
    let rank = plant.c.w - select(0.0, 2.0, plant.c.w >= 2.0);
    if thinned(rank, distance(view.world_position.xyz, foot)) >= 1.0 {
        // Thinned out: below the ground already.
        var out: VertexOutput;
        out.position = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        return out;
    }
    // Model space → cell space: scaled, turned about the vertical, leaned onto the slope,
    // moved to the plant's spot.
    let scaled = vec3<f32>(model.a.xy * scale_xy, model.a.z * scale_z);
    let yaw = plant.c.xy;
    var turned = vec3<f32>(yaw.x * scaled.x - yaw.y * scaled.y, yaw.y * scaled.x + yaw.x * scaled.y, scaled.z);
    let ground = plant.b.xyz;
    if plant.c.w >= 2.0 {
        turned = lean_onto(ground, turned);
    }
    let position = at + turned;
    var normal = ground;
    @if(GRASS_TUFT_NORMALS) normal = grass_canopy_normal(position, at, ground, max(grass.motion.w * scale_z, 6.0), max(grass.shape.x * scale_xy, 4.0));
    let uv_b = vec2<f32>(model.a.w, max(turned.z, 0.0));
    let color = model.c.rgb * plant.a.w;
    return grass_vertex(vertex.instance_index, position, normal, model.b.xy, uv_b, color, foot, rank);
}

@if(!PREPASS_PIPELINE) @fragment
fn fragment(
    in: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    @if(!PREPASS_PIPELINE && VISIBILITY_RANGE_DITHER) visibility_range_dither(in.position, in.visibility_range_dither);
    // The plant's wetness from the colour's alpha (grass_vertex), the alpha set back to 1; a
    // negative alpha (VEG_WET_UNOWNED): the plant does not own its pixels. Without vertex colours
    // it never does (the composite wets it).
    // `veg_wetting`: the map's head on (the vertex stage read it), so the wet composite may draw;
    // without vertex colours the stage says nothing and Advanced weather alone stands for it.
    var veg_in = in;
    var veg_w = 0.0;
    var veg_own = false;
    var veg_wetting = globals.nvf_weather.x > 0.5;
    @if(VERTEX_COLORS) {
        veg_own = in.color.a >= 0.0;
        veg_wetting = veg_own;
        veg_w = max(in.color.a, 0.0);
        veg_in.color.a = 1.0;
    }
    var pbr_input = pbr_input_from_standard_material(veg_in, is_front);
    let cutoff = max(pbr_input.material.alpha_cutoff, 0.01);
    let alpha = pbr_input.material.base_color.a;
    @if(!PREPASS_PIPELINE && GRASS_COVERAGE) let coverage = saturate(alpha / cutoff);
    @if(!PREPASS_PIPELINE && GRASS_COVERAGE) if coverage < 0.03 {
        discard;
    }
    @if(!PREPASS_PIPELINE && !GRASS_COVERAGE) let coverage = 1.0;
    // PREPASS_COVERAGE (nvf_assets `grass_edges`): the depth prepass wrote the blade on the
    // samples it covers and the depth test is for equality: nothing to test here.
    @if(!PREPASS_PIPELINE && !GRASS_COVERAGE && !PREPASS_COVERAGE) if alpha < cutoff {
        discard;
    }
    pbr_input.material.base_color.a = 1.0;
    // With alpha to coverage a blade owns its pixel only where it covers it whole (nvforever::veg_wet
    // `VEG_WET_SOLID`): a partial edge is the composite's, its look not taken here.
    @if(GRASS_COVERAGE) veg_own = veg_own && coverage >= VEG_WET_SOLID;
    // Canopy shading: the dense root darker (occlusion and colour), the tips open.
    @if(!PREPASS_PIPELINE && NVF_CANOPY) var canopy_tip = 0.5;
    @if(!PREPASS_PIPELINE && NVF_CANOPY) {
        @if(VERTEX_UVS_B) canopy_tip = saturate(max(in.uv_b.x, in.uv_b.y / max(grass.motion.w, 6.0)));
        let root_ao = mix(0.32, 1.0, pow(canopy_tip, 0.65));
        pbr_input.diffuse_occlusion *= vec3<f32>(root_ao);
        let root_grounding = mix(0.68, 1.0, smoothstep(0.0, 0.28, canopy_tip));
        pbr_input.material.base_color = vec4<f32>(pbr_input.material.base_color.rgb * root_grounding, pbr_input.material.base_color.a);
    }
    // Wet (nvforever::veg_wet): a little darker, a wide restrained sheen fading out with distance.
    if veg_own && veg_w > 0.0 {
        let veg_look = veg_wet_look(veg_w, VEG_GRASS_DARKEN, VEG_GRASS_SHEEN, distance(view.world_position.xyz, in.world_position.xyz));
        pbr_input.material.base_color = vec4<f32>(pbr_input.material.base_color.rgb * veg_look.x, pbr_input.material.base_color.a);
        pbr_input.material.perceptual_roughness = veg_wet_roughness(pbr_input.material.perceptual_roughness, veg_look.y);
        pbr_input.material.reflectance = veg_wet_reflectance(pbr_input.material.reflectance, veg_look.y);
    }
    var out: FragmentOutput;
    // Grass weighs the ambient light and the sun differently from other surfaces
    // (grass.md §5): the two parts of the display-value lighting sum (nvforever lights.rs
    // DISPLAY_HELPERS) are scaled, each by its factor's display value, so that either part
    // alone is scaled by the factor as light. Under Physical lighting the sun keeps its whole
    // light and the canopy's root shading grounds the tuft instead [design, #3828's branch].
    @if(NVF_PHYSICAL_PBR) let grass_weights = vec2<f32>(1.0, 1.0);
    @if(!NVF_PHYSICAL_PBR) let grass_weights = pow(max(grass.light.xy, vec2(0.0)), vec2(1.0 / 2.2));
    var lit = nvf_apply_pbr_lighting(pbr_input, grass_weights).rgb;
    // [design, #8634] NVForever surface buffer, the general writer (nvf_assets
    // surface_buffer.wesl): the normal and perceptual roughness the call above lit with (the
    // ground's normal, or under Physical lighting the tuft's, GRASS_TUFT_NORMALS'
    // `grass_canopy_normal`), mark 0, W 0; foliage.
    @if(NVF_SURFACE_BUFFER && !PREPASS_PIPELINE) {
        out.nvf_surface_0 = nvf_surface_0(pbr_input.N, pbr_input.material.perceptual_roughness, MARK_NONE);
        out.nvf_surface_1 = nvf_surface_1(vec3(0.0), KIND_FOLIAGE);
    }
    // Backlit desert scrub translucency fallback under Physical lighting when SSS is off
    // (when SSS is on, grass.rs `specialize_grass` enables NVF_FOLIAGE_SSS for full multi-light
    // foliage transmission inside nvf_apply_pbr_lighting). Its sun is shaded as the light
    // loop shades the surface's own: the cascade shadow C (read past the blade, toward the
    // light), the contact shadows S (the occlusion pass's, Bevy's), then V = K * min(C, T)
    // for the outdoor sun [design, #6075].
    @if(!PREPASS_PIPELINE && NVF_CANOPY && !NVF_FOLIAGE_SSS) {
        let view_z = dot(vec4<f32>(view.view_from_world[0].z, view.view_from_world[1].z, view.view_from_world[2].z, view.view_from_world[3].z), in.world_position);
        let albedo = pbr_input.material.base_color.rgb;
        let tip_weight = mix(0.35, 1.0, canopy_tip);
        let ndotv = max(abs(dot(pbr_input.N, pbr_input.V)), 0.0001);
        let rim_grazing = pow(1.0 - saturate(ndotv), 2.5);
        @if(NVF_AMBIENT_OCCLUSION) let sun_contact = nvf_physical_occlusion(in.position.xy, -view_z).z;
        for (var i = 0u; i < lights.n_directional_lights; i += 1u) {
            let light = lights.directional_lights[i];
            let L = light.direction_to_light;
            if L.y <= -0.05 {
                continue;
            }
            var sh = 1.0;
            if (light.flags & DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u {
                let back_pos = in.world_position + vec4<f32>(L * 6.0, 0.0);
                let back_n = select(pbr_input.world_normal, -pbr_input.world_normal, dot(pbr_input.N, L) < 0.0);
                sh = fetch_directional_shadow(i, back_pos, back_n, view_z, in.position.xy);
                // The occlusion pass's sun contact on the first light of a world view.
                @if(NVF_AMBIENT_OCCLUSION)
                if i == 0u && lights.ambient_color.a < 0.0 {
                    sh *= sun_contact;
                }
            }
            @if(CONTACT_SHADOWS && DEPTH_PREPASS)
            if contact_shadows_settings.linear_steps > 0u && sh > 0.0
                    && (light.flags & DIRECTIONAL_LIGHT_FLAGS_CONTACT_SHADOWS_ENABLED_BIT) != 0u {
                sh *= calculate_contact_shadow(in.world_position.xyz, in.position.xy, L, contact_shadows_settings.linear_steps);
            }
            @if(NVF_SUN_VISIBILITY)
            if (light.flags & DIRECTIONAL_LIGHT_FLAGS_NVF_OUTDOOR_SUN_BIT) != 0u {
                sh = nvf_sun_visibility(in.world_position.xyz, L, sh, view_z);
            }
            if sh <= 0.001 {
                continue;
            }
            let back_wrap = saturate((-dot(pbr_input.N, L) + 0.42) / 1.42);
            let path_len = 0.42 / max(back_wrap, 0.30);
            let beer = exp(-vec3<f32>(0.18, 0.16, 1.15) * path_len);
            let cos_a = dot(pbr_input.V, -L);
            let g = 0.58;
            let denom = max(1.0 + g * g - 2.0 * g * cos_a, 0.05);
            let hg = (1.0 - g * g) / (2.0 * denom * sqrt(denom));
            let phase = mix(0.65, min(hg, 3.2), 0.58);
            let transmission = albedo * (0.32 * back_wrap * phase * sh * tip_weight) * beer;
            let forward_rim = pow(saturate(cos_a * 0.5 + 0.5), 3.0);
            let sheen = albedo * (rim_grazing * (0.12 + 0.32 * forward_rim) * sh * tip_weight) * vec3<f32>(1.15, 1.02, 0.78);
            lit += (transmission + sheen) * light.color.rgb * (view.exposure / 3.14159265);
        }
    }
    // Embers while the patch burns, flickering, brighter at the foot [chosen].
    let burn = burn_at(in.world_position.xyz);
    if burn > 0.004 && burn < 0.5 {
        let p = in.world_position.xyz;
        let flicker = 0.65 + 0.35 * sin(globals.time * 9.0 + p.x * 0.11 + p.z * 0.07);
        var low = 1.0;
        @if(VERTEX_UVS_B) low = 1.0 - saturate(in.uv_b.y / 60.0) * 0.6;
        lit += vec3<f32>(1.0, 0.32, 0.06) * (0.9 * flicker * low);
    }
    out.color = vec4(lit, 1.0);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    // The vegetation mark (nvforever::veg_wet `VEG_WET_MARK`) where the blade owns its pixel: the
    // wet ground's composite leaves it to the look above. Elsewhere the coverage as before (1
    // without alpha to coverage; from VEG_WET_SOLID whole while the map is on and the composite may
    // draw, so no resolved mix of it reads as a mark; with the map off exactly as authored).
    out.color.a = select(select(coverage, 1.0, veg_wetting && coverage >= VEG_WET_SOLID), VEG_WET_MARK, veg_own);
    return out;
}
