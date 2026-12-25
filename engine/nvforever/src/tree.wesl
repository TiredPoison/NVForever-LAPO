// SpeedTree trees (tree.rs): vertex shader for the bark (TREE_BARK) and the leaf cards
// (TREE_LEAVES), used for the main pass and the prepass (depth, shadows) so both see the
// same motion.
//
// Leaf cards: each card's four vertices sit at the leaf's position; UV_1 holds the
// corner's offset in the card's plane (local units, x right, y up). The card is spread
// in the plane of the view, so it always faces the camera (and, in the shadow pass, the
// light).
//
// Distant tree billboards (TREE_BILLBOARD, treelod.rs): every vertex of a card sits at
// the tree's foot; UV_1 holds the corner's offset (x right, y up, game units). The card
// stands upright and turns about the vertical towards the camera (the view position, so
// each tree faces it on its own). Their height in the uniform is zero: they stand still.
//
// Wind: the frame's one wind (the view globals: direction, strength, how far the gusts have
// been carried; wind_field.rs). With the shared gust field (Advanced weather) a tree leans
// with the gust at its foot, read as the grass reads it (wind_field.wesl), by the push every
// plant answers alike (`nvf_wind_push`), and bends rather than stretches; a shrub leans
// further than a big tree. Within the lean a shrub shivers, and a big tree sways on its own slow
// beat (`nvf_tree_sway`: no quick motion in the wood); its cards flutter within the gust,
// quicker and wider in hard wind. Without the field (Advanced
// weather off, NVF_WIND_FIELD=0) it rocks along the wind on its own timer as it did before:
// speeds from the TREE record's rock and rustle speeds, strength from the weather's wind.
// Amplitudes and the mapping to frequencies are chosen by eye (speedtree.md §6).
//
// The fragment shader (leaf cards and billboards, main pass) is Bevy's standard one with
// the sun's shadow taken outside the crown on leaf cards (NVF_CROWN_SHADOW) and
// soft cut-out edges where the view is multisampled (SOFT_EDGES; nvf_assets
// nif_material.rs `soft_edges`). The bark's (TREE_BARK) is Bevy's standard forward fragment
// (bevy_pbr pbr.wesl: alpha test, clustered decals, lighting). All three take the wet look of
// nvforever::veg_wet, read once per tree at its root (the instance's origin; a billboard, beyond
// the map's ring, at its pixel, which reads the weather-wide film there): leaves and billboards
// darken a little and take a wide, restrained sheen faded out with distance, bark darkens more
// and takes no gloss (veg_wet.rs module notes).

import bevy_pbr::{
    render::mesh_functions,
    render::mesh_view_bindings::view,
    render::view_transformations::position_world_to_clip,
};
import bevy_render::globals::Globals;
import nvforever::wind_field::{nvf_tree_sway, nvf_wind_gust, nvf_wind_push, nvf_local_wind_offset, nvf_local_wind_bend};
@if(PREPASS_PIPELINE) import bevy_pbr::prepass::io::{Vertex, VertexOutput};
@if(!PREPASS_PIPELINE) import bevy_pbr::render::forward_io::{Vertex, VertexOutput, FragmentOutput};
@if(!PREPASS_PIPELINE) import bevy_pbr::render::mesh_view_bindings::globals;
@if(!PREPASS_PIPELINE) import bevy_pbr::render::pbr_fragment::pbr_input_from_standard_material;
@if(!PREPASS_PIPELINE) import bevy_pbr::render::pbr_functions::{alpha_discard, apply_pbr_lighting, main_pass_post_lighting_processing};
@if(!PREPASS_PIPELINE && VISIBILITY_RANGE_DITHER) import bevy_pbr::render::pbr_functions::visibility_range_dither;
@if(!PREPASS_PIPELINE && TREE_BARK) import bevy_pbr::decal::clustered::apply_decals;
@if(!PREPASS_PIPELINE) import nvforever::veg_wet::{veg_wet_film, veg_wet_foliage, veg_wet_bark, veg_wet_look, veg_wet_roughness, veg_wet_reflectance, veg_wet_on, VEG_WET_MARK, VEG_WET_SOLID, VEG_LEAF_DARKEN, VEG_LEAF_SHEEN, VEG_BARK_DARKEN};
@if(PREPASS_PIPELINE && MOTION_VECTOR_PREPASS) import bevy_pbr::prepass::bindings::previous_view_uniforms;
// NVForever surface buffer, the general writer's encoding (#8634).
@if(NVF_SURFACE_BUFFER && !PREPASS_PIPELINE) import nvf_assets::surface_buffer::{nvf_surface_0, nvf_surface_1, MARK_NONE, KIND_FOLIAGE};
// The prepass view bind group holds the globals at binding 1 (the main pass at 11).
@if(PREPASS_PIPELINE) @group(0) @binding(1) var<uniform> globals: Globals;

struct TreeWind {
    // x: unused; y: rock angular speed; z: rustle angular speed (rad/s); w: tree height in
    // local units (0: stands still, the billboards).
    motion: vec4<f32>,
    // Leaf cards: the crown sphere (local units: centre xyz, radius w) for the sun's
    // shadow (NVF_CROWN_SHADOW); zero elsewhere.
    crown: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> tree_wind: TreeWind;
// The vegetation's wetness map (veg_wet.rs `VegWetImage`), read with textureLoad only.
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var veg_wet_map: texture_2d<f32>;

// Without the shared field: how far the top of the tree moves along the wind, as a fraction of
// its height, at full strength [tuned by eye].
const ROCK: f32 = 0.25;
// Leaf flutter along the wind (fraction of the card size) and tilt (radians) at full
// strength [tuned by eye].
const FLUTTER: f32 = 0.08;
const TILT: f32 = 0.35;

// With the shared field: how far the top leans along the wind for a push of 1, as a share of the
// height, for a shrub and a big tree [design: a shrub's top about 20 % of its height in a gust of a
// usual breeze (strength 0.2, push about 0.27), about half in a storm's (0.7, push about 0.7); a big
// tree a third of that]. tree.rs `SWAY` holds the bounds' room for it.
const LEAN_SHRUB: f32 = 0.7;
const LEAN_TREE: f32 = 0.24;
// The height (game units) up to which a plant counts as a shrub and from which as a big tree
// [design].
const SHRUB_HEIGHT: f32 = 150.0;
const TREE_HEIGHT: f32 = 400.0;
// A shrub's own swings, as a share of its lean: a shiver [tuned by eye].
const SHIVER: f32 = 0.3;
// A big tree's slow sway, as a share of its lean, along the wind and across it (plant_wind.wesl's
// trees alike).
const SWAY_ALONG: f32 = 0.35;
const SWAY_ACROSS: f32 = 0.2;
// The share of the local wind's push (`rock`) a big tree's top takes of a shrub's [design: as its
// lean is to a shrub's, LEAN_TREE to LEAN_SHRUB].
const LOCAL_BIG: f32 = 0.34;
// The distance a big tree reads the gusts as from: too far for the ripples, which are smaller
// than its crown.
const GUST_FROM: f32 = 5000.0;

// Whether the pass's camera is the player's: not in the shadow pass, whose view position is the
// light's (as grass.wesl has it).
@if(PREPASS_PIPELINE && VIEW_PROJECTION_ORTHOGRAPHIC) fn viewer_distance(camera: vec3<f32>, foot: vec3<f32>) -> f32 { return 0.0; }
@if(!PREPASS_PIPELINE || !VIEW_PROJECTION_ORTHOGRAPHIC) fn viewer_distance(camera: vec3<f32>, foot: vec3<f32>) -> f32 { return distance(camera, foot); }

// How much of a big tree a plant `height` game units tall is: 0 a shrub, 1 a big tree.
fn bigness(height: f32) -> f32 {
    return smoothstep(SHRUB_HEIGHT, TREE_HEIGHT, height);
}

// The gust at the foot of the tree placed by `world_from_local`, `far` units from the viewer:
// 0-1, 0.5 the mean (always, without the shared field). A shrub reads it as the grass around it
// does; a big tree as from GUST_FROM, without the ripples.
fn tree_gust(world_from_local: mat4x4<f32>, wind: vec4<f32>, shared_field: bool, carried: vec2<f32>, far: f32) -> f32 {
    if !shared_field || wind.w <= 0.0 || tree_wind.motion.w <= 0.0 {
        return 0.5;
    }
    let height = tree_wind.motion.w * length(world_from_local[0].xyz);
    return nvf_wind_gust(world_from_local[3].xz, carried, wind.w, max(far, GUST_FROM * bigness(height)));
}

// World-space offset of a point `local` (game space, z up) of the tree placed by
// `world_from_local`.
fn rock(world_from_local: mat4x4<f32>, local: vec3<f32>, wind: vec4<f32>, shared_field: bool, gust: f32, time: f32) -> vec3<f32> {
    let height = tree_wind.motion.w;
    if height <= 0.0 {
        return vec3<f32>(0.0);
    }
    let origin = world_from_local[3].xyz;
    let scale = length(world_from_local[0].xyz);
    let h = clamp(local.z / height, 0.0, 1.5);
    // Each tree has its own phase, from where it stands.
    let phase = dot(origin.xz, vec2<f32>(0.0131, 0.0173));
    if !shared_field {
        // Seconds since start-up (wraps after an hour: one jump in the motion per hour).
        let t = time * tree_wind.motion.y;
        // Leaning with the wind, plus two unrelated swings.
        let swings = 0.35 * sin(t + phase) + 0.15 * sin(2.31 * t + 1.7 * phase);
        return wind.xyz * (wind.w * ROCK * h * h * height * scale * (0.5 + swings));
    }
    // One wind: the gust leans the tree, its own swings are a share of the lean, so it calms in a
    // lull with the grass around it: a shrub's a shiver at the quicker rustle speed, a big tree's
    // the slow sway.
    let big = bigness(height * scale);
    let sway = nvf_tree_sway(origin.xz, height * scale, time) * big;
    let t = time * tree_wind.motion.z;
    let shiver = 0.35 * sin(t + phase) + 0.15 * sin(2.31 * t + 1.7 * phase);
    let lean = mix(LEAN_SHRUB, LEAN_TREE, big) * nvf_wind_push(wind.w, gust);
    let along = lean * h * h * height * scale * (1.0 + SHIVER * (1.0 - big) * shiver + SWAY_ALONG * sway.x);
    let across = lean * h * h * height * scale * SWAY_ACROSS * sway.y;
    // Bent, not stretched: the point keeps its distance from the foot (grass.wesl `sway`).
    let z = max(local.z, 0.0) * scale;
    let drop = z - sqrt(max(z * z - along * along - across * across, 0.0));
    let leant = wind.xyz * along + vec3<f32>(-wind.z, 0.0, wind.x) * across - vec3<f32>(0.0, drop, 0.0);
    // The local wind (wind_field.wesl; local_wind.rs: a shot, a blast, a swing, a creature going
    // by): its push at the point's own place, on top of the gust's lean and in a calm too, by the
    // lean's own weight over the height (the foot and the low trunk stand; a big tree takes
    // LOCAL_BIG of it), bent and not stretched. Without a source alive (the row off, too) this is
    // one uniform test. The frame before is given this frame's table: a source's own coming and
    // going is not in the motion vectors.
    if globals.nvf_local_wind_info.x > 0.0 {
        let at = (world_from_local * vec4<f32>(local, 1.0)).xyz;
        let push = nvf_local_wind_offset(globals.nvf_local_wind_info, globals.nvf_local_wind, at);
        return nvf_local_wind_bend(leant, push.xz * (h * h * mix(1.0, LOCAL_BIG, big)), z);
    }
    return leant;
}

// How far a leaf card rustles: it tilts by TILT times this (radians) and flutters along the
// wind by FLUTTER times this of its size. `phase` is the card's own.
fn rustle(time: f32, phase: f32, wind: vec4<f32>, shared_field: bool, gust: f32) -> f32 {
    let t = time * tree_wind.motion.z;
    if !shared_field {
        return wind.w * sin(t + phase) * (0.6 + 0.8 * gust);
    }
    // Within the gust: wider the harder it pushes, and livelier with a quicker second flutter.
    let push = nvf_wind_push(wind.w, gust);
    return 1.4 * push * (sin(t + phase) + 0.6 * push * sin(2.7 * t + 1.3 * phase));
}

@vertex
fn vertex(vertex: Vertex) -> VertexOutput {
    var out: VertexOutput;
    let world_from_local = mesh_functions::get_world_from_local(vertex.instance_index);
    let base = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(vertex.position, 1.0)).xyz;
    let shared_field = globals.nvf_weather.x > 0.5;
    let wind = globals.nvf_wind;
    let gust = tree_gust(world_from_local, wind, shared_field, globals.nvf_drift.xy, viewer_distance(view.world_position.xyz, world_from_local[3].xyz));
    var world = base + rock(world_from_local, vertex.position, wind, shared_field, gust, globals.time);

    // Bevy space: y is up. Right = up x (towards the camera, flattened).
    @if(TREE_BILLBOARD && VERTEX_UVS_B) let to_cam = view.world_position.xyz - base;
    @if(TREE_BILLBOARD && VERTEX_UVS_B) var flat = vec2<f32>(to_cam.x, to_cam.z);
    @if(TREE_BILLBOARD && VERTEX_UVS_B) var right = vec3<f32>(1.0, 0.0, 0.0);
    @if(TREE_BILLBOARD && VERTEX_UVS_B) if (dot(flat, flat) > 1e-6) {
        flat = normalize(flat);
        right = vec3<f32>(flat.y, 0.0, -flat.x);
    }
    @if(TREE_BILLBOARD && VERTEX_UVS_B) world += right * vertex.uv_b.x + vec3<f32>(0.0, vertex.uv_b.y, 0.0);
    @if(TREE_BILLBOARD && VERTEX_UVS_B) out.uv_b = vertex.uv_b;

    // Rustle: each card (all four corners share its position) gets its own phase.
    @if(TREE_LEAVES && VERTEX_UVS_B) let s = length(world_from_local[0].xyz);
    @if(TREE_LEAVES && VERTEX_UVS_B) let phase = dot(vertex.position, vec3<f32>(311.7, 173.3, 237.1));
    @if(TREE_LEAVES && VERTEX_UVS_B) let r = rustle(globals.time, phase, wind, shared_field, gust);
    @if(TREE_LEAVES && VERTEX_UVS_B) let a = TILT * r;
    @if(TREE_LEAVES && VERTEX_UVS_B) let c = cos(a);
    @if(TREE_LEAVES && VERTEX_UVS_B) let sn = sin(a);
    @if(TREE_LEAVES && VERTEX_UVS_B) let corner = vec2<f32>(c * vertex.uv_b.x - sn * vertex.uv_b.y, sn * vertex.uv_b.x + c * vertex.uv_b.y);
    @if(TREE_LEAVES && VERTEX_UVS_B) let size = length(vertex.uv_b);
    @if(TREE_LEAVES && VERTEX_UVS_B) let right = view.world_from_view[0].xyz;
    @if(TREE_LEAVES && VERTEX_UVS_B) let up = view.world_from_view[1].xyz;
    @if(TREE_LEAVES && VERTEX_UVS_B) world += (right * corner.x + up * corner.y) * s;
    @if(TREE_LEAVES && VERTEX_UVS_B) world += wind.xyz * (FLUTTER * size * s * r);
    @if(TREE_LEAVES && VERTEX_UVS_B) out.uv_b = vertex.uv_b;

    out.world_position = vec4<f32>(world, 1.0);
    out.position = position_world_to_clip(world);
    @if(VERTEX_UVS_A) out.uv = vertex.uv;
    @if(TREE_BARK && VERTEX_UVS_B) out.uv_b = vertex.uv_b;

    @if(PREPASS_PIPELINE && UNCLIPPED_DEPTH_ORTHO_EMULATION) out.unclipped_depth = out.position.z;
    @if(PREPASS_PIPELINE && UNCLIPPED_DEPTH_ORTHO_EMULATION) out.position.z = min(out.position.z, 1.0);
    @if(PREPASS_PIPELINE && NORMAL_PREPASS_OR_DEFERRED_PREPASS && VERTEX_NORMALS) out.world_normal = mesh_functions::mesh_normal_local_to_world(vertex.normal, vertex.instance_index);
    @if(PREPASS_PIPELINE && NORMAL_PREPASS_OR_DEFERRED_PREPASS && !VERTEX_NORMALS) out.world_normal = view.world_from_view[2].xyz;
    @if(PREPASS_PIPELINE && MOTION_VECTOR_PREPASS) {
        let previous_model = mesh_functions::get_previous_world_from_local(vertex.instance_index);
        let previous_base = mesh_functions::mesh_position_local_to_world(previous_model, vec4(vertex.position, 1.0)).xyz;
        let previous_time_unwrapped = globals.time - globals.delta_time;
        let previous_time = select(previous_time_unwrapped, previous_time_unwrapped + 3600.0, previous_time_unwrapped < 0.0);
        // The view transform is rigid: its transposed rotation and translation recover the
        // previous camera position without a matrix inverse.
        let v = previous_view_uniforms.view_from_world;
        let rotation = transpose(mat3x3(v[0].xyz, v[1].xyz, v[2].xyz));
        let camera = -(rotation * v[3].xyz);
        // The wind and the gusts' displacement as the frame before had them (globals.wesl).
        let previous_wind = globals.nvf_previous_wind;
        let previous_shared = globals.nvf_weather.z > 0.5;
        let previous_gust = tree_gust(previous_model, previous_wind, previous_shared, globals.nvf_drift.zw, viewer_distance(camera, previous_model[3].xyz));
        var previous_world = previous_base + rock(previous_model, vertex.position, previous_wind, previous_shared, previous_gust, previous_time);
        @if((TREE_BILLBOARD || TREE_LEAVES) && VERTEX_UVS_B) {
            @if(TREE_BILLBOARD) {
                let to_camera = camera - previous_base;
                var previous_flat = vec2(to_camera.x, to_camera.z);
                var previous_right = vec3(1.0, 0.0, 0.0);
                if dot(previous_flat, previous_flat) > 1e-6 {
                    previous_flat = normalize(previous_flat);
                    previous_right = vec3(previous_flat.y, 0.0, -previous_flat.x);
                }
                previous_world += previous_right * vertex.uv_b.x + vec3(0.0, vertex.uv_b.y, 0.0);
            }
            @if(TREE_LEAVES) {
                let scale = length(previous_model[0].xyz);
                let previous_phase = dot(vertex.position, vec3(311.7, 173.3, 237.1));
                let previous_rustle = rustle(previous_time, previous_phase, previous_wind, previous_shared, previous_gust);
                let angle = TILT * previous_rustle;
                let previous_c = cos(angle);
                let previous_sn = sin(angle);
                let previous_corner = vec2(previous_c * vertex.uv_b.x - previous_sn * vertex.uv_b.y, previous_sn * vertex.uv_b.x + previous_c * vertex.uv_b.y);
                previous_world += (rotation[0] * previous_corner.x + rotation[1] * previous_corner.y) * scale;
                previous_world += previous_wind.xyz * (FLUTTER * length(vertex.uv_b) * scale * previous_rustle);
            }
        }
        out.previous_world_position = vec4(previous_world, 1.0);
    }
    @if(!PREPASS_PIPELINE && VERTEX_NORMALS) {
        var wn = mesh_functions::mesh_normal_local_to_world(vertex.normal, vertex.instance_index);
        // Canopy shading (Physical lighting): a leaf card's normal bent out toward its
        // corners, so a card reads as part of a rounded clump [design, #3828's branch].
        @if(!PREPASS_PIPELINE && TREE_LEAVES && VERTEX_UVS_B && NVF_CANOPY) {
            wn = normalize(wn + (right * corner.x + up * corner.y) * (0.28 / max(size, 1.0)));
        }
        out.world_normal = wn;
    }

    @if(VERTEX_COLORS) out.color = vertex.color;
    @if(VERTEX_OUTPUT_INSTANCE_INDEX) out.instance_index = vertex.instance_index;
    @if(VISIBILITY_RANGE_DITHER) out.visibility_range_dither = mesh_functions::get_visibility_range_dither_level(
        vertex.instance_index, world_from_local[3]);
    return out;
}

@if(!PREPASS_PIPELINE) @fragment
fn fragment(
    in: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    @if(!PREPASS_PIPELINE && VISIBILITY_RANGE_DITHER) visibility_range_dither(in.position, in.visibility_range_dither);
    var pbr_input = pbr_input_from_standard_material(in, is_front);
    // The share of the pixel's samples the leaf covers: 1 at the cutoff and above, falling
    // to 0 within a pixel outside it.
    @if(!PREPASS_PIPELINE && SOFT_EDGES) let edge_alpha = pbr_input.material.base_color.a;
    @if(!PREPASS_PIPELINE && SOFT_EDGES) let edge = saturate((edge_alpha - pbr_input.material.alpha_cutoff) / max(fwidth(edge_alpha), 0.0001) + 1.0);
    @if(!PREPASS_PIPELINE && SOFT_EDGES) if edge <= 0.0 {
        discard;
    }
    @if(!PREPASS_PIPELINE && SOFT_EDGES) pbr_input.material.base_color.a = 1.0;
    // PREPASS_COVERAGE (nvf_assets `soft_edges`): the depth prepass wrote the card on the
    // samples it covers and the depth test is for equality: nothing to test here.
    @if(!PREPASS_PIPELINE && PREPASS_COVERAGE) pbr_input.material.base_color.a = 1.0;
    @if(!PREPASS_PIPELINE && !SOFT_EDGES && !PREPASS_COVERAGE) pbr_input.material.base_color = alpha_discard(pbr_input.material.flags, pbr_input.material.alpha_cutoff, pbr_input.material.base_color);
    // Bark: Bevy's standard fragment's clustered decals.
    @if(!PREPASS_PIPELINE && TREE_BARK) apply_decals(&pbr_input);
    // Wet (nvforever::veg_wet): one value for the whole tree, from its root, so a card swaying
    // across a cell's edge keeps it. The fragment owns its pixel (writes the mark below, takes the
    // look) only with Advanced weather on and the map on, and with alpha to coverage only where it
    // covers the pixel whole (VEG_WET_SOLID); otherwise the wet composite owns it. Off: one
    // uniform test, no texel read, no transform rebuilt. `veg_wetting`: the map's head on, so the
    // wet composite may draw (veg_wet.rs: the head is on while rain falls or anything shows wet).
    let veg_live = globals.nvf_weather.x > 0.5;
    let veg_wetting = veg_live && veg_wet_on(veg_wet_map);
    var veg_own = false;
    if veg_wetting {
        veg_own = true;
        @if(SOFT_EDGES) veg_own = edge >= VEG_WET_SOLID;
    }
    if veg_own {
        @if(!TREE_BILLBOARD) let veg_from = mesh_functions::get_world_from_local(in.instance_index);
        @if(!TREE_BILLBOARD) let veg_root = veg_from[3].xyz;
        @if(!TREE_BILLBOARD) let veg_height = tree_wind.motion.w * length(veg_from[0].xyz);
        @if(TREE_BILLBOARD) let veg_root = in.world_position.xyz;
        @if(TREE_BILLBOARD) let veg_height = 0.0;
        let veg_film = veg_wet_film(veg_wet_map, veg_root, veg_height);
        if veg_film > 0.0 {
            let veg_far = distance(view.world_position.xyz, veg_root);
            @if(TREE_BARK) let veg_look = veg_wet_look(veg_wet_bark(veg_film), VEG_BARK_DARKEN, 0.0, veg_far);
            @if(!TREE_BARK) let veg_look = veg_wet_look(veg_wet_foliage(veg_film), VEG_LEAF_DARKEN, VEG_LEAF_SHEEN, veg_far);
            pbr_input.material.base_color = vec4<f32>(pbr_input.material.base_color.rgb * veg_look.x, pbr_input.material.base_color.a);
            pbr_input.material.perceptual_roughness = veg_wet_roughness(pbr_input.material.perceptual_roughness, veg_look.y);
            pbr_input.material.reflectance = veg_wet_reflectance(pbr_input.material.reflectance, veg_look.y);
        }
    }
    // Leaf cards receive no shadows (tree.rs `spawn`); the sun's comes from where its ray
    // leaves the crown (vendored bevy_pbr pbr_functions.wesl, "crown shadow"), the crown
    // leaning with the tree. The gust is the mean one: this is a fragment's work, and the crown
    // is off by about a third of its height at most (a shrub in a full gust of a full gale;
    // a big tree a third of that).
    @if(!PREPASS_PIPELINE && NVF_CROWN_SHADOW) {
        let world_from_local = mesh_functions::get_world_from_local(in.instance_index);
        let crown = tree_wind.crown.xyz;
        let centre = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(crown, 1.0)).xyz
            + rock(world_from_local, crown, globals.nvf_wind, globals.nvf_weather.x > 0.5, 0.5, globals.time);
        pbr_input.nvf_crown = vec4<f32>(centre, tree_wind.crown.w * length(world_from_local[0].xyz));
    }
    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);
    // [design, #8634] NVForever surface buffer, the general writer (nvf_assets
    // surface_buffer.wesl): the normal and perceptual roughness the call above lit with, mark 0, W
    // 0; foliage (this fragment serves leaf cards and billboards alone; the bark is drawn by
    // Bevy's own material).
    @if(NVF_SURFACE_BUFFER && !PREPASS_PIPELINE) {
        out.nvf_surface_0 = nvf_surface_0(pbr_input.N, pbr_input.material.perceptual_roughness, MARK_NONE);
        out.nvf_surface_1 = nvf_surface_1(vec3(0.0), KIND_FOLIAGE);
    }
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    // The vegetation mark (nvforever::veg_wet `VEG_WET_MARK`) where the fragment owns its pixel:
    // the wet ground's composite leaves it to the look above. Elsewhere the alpha as before: the
    // edge with alpha to coverage (from VEG_WET_SOLID whole while the map is on and the composite
    // may draw, so no resolved mix of it reads as a mark; with the map off exactly as authored),
    // else 1.
    @if(SOFT_EDGES) out.color.a = select(select(edge, 1.0, veg_wetting && edge >= VEG_WET_SOLID), VEG_WET_MARK, veg_own);
    @if(!SOFT_EDGES) out.color.a = select(1.0, VEG_WET_MARK, veg_own);
    return out;
}
