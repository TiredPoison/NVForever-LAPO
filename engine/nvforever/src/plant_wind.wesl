// Placed plants (creosote bushes, yuccas, Joshua trees: nvf_assets model/plant.rs): the
// vertex stage of their NIF material in the main pass, the prepass and the shadow maps
// (nif_material.rs `specialize`), so every pass moves a vertex alike and the depth the
// prepass holds is the one the main pass tests for equality. Bevy's mesh vertex stage
// otherwise, output for output.
//
// UV_1 of a plant's mesh: x the share of the bend the vertex takes (0 at the model's foot,
// up to its stiffness at the top; negative on the leaves, which also swing), y its height
// above the foot in the shape's own units; a tree's leaves have those of the wood they are held
// by. Location 9: xyz a leaf's vertex from the point its leaf or leafy head is held at, w the
// head's beat (-1: wood). Location 10: xyz the model's origin, the same for all its shapes, w a
// tree's height, 0 for a bush (both in the shape's own space).
//
// Three motions, each on what it belongs to:
// - the gust leans the whole plant, as it leans the grass around it;
// - a tree with wood sways on its own slow beat (`nvf_tree_sway`), one phase for the whole tree,
//   by height alone, so the trunk and the limbs never ripple;
// - its leaves swing about the point they are held at: each head nods on its own beat, and the
//   leaves of a head, by the way they point, ripple one after the other. They turn about that
//   point rather than stretch, and what is at the branch stays at the branch.
//
// Wind: the frame's one wind and its gust field (wind_field.wesl), read as the trees read it
// (tree.wesl): the gust at the plant's place, without the small ripples (they would set the
// shapes of one plant apart), pushes as it pushes every plant (`nvf_wind_push`); the plant
// bends rather than stretches (grass.wesl `sway`). Leaves move within the gust, quicker and
// wider the harder it blows. With Advanced weather off
// (the field switched off) or no wind, every vertex is where Bevy's stage puts it.

import bevy_pbr::{
    render::mesh_functions,
    render::view_transformations::position_world_to_clip,
};
import bevy_render::globals::Globals;
import nvforever::wind_field::{nvf_tree_sway, nvf_wind_gust, nvf_wind_push, nvf_local_wind_offset, nvf_local_wind_bend};
@if(PREPASS_PIPELINE) import bevy_pbr::prepass::io::{Vertex, VertexOutput, decompress_vertex};
@if(!PREPASS_PIPELINE) import bevy_pbr::render::forward_io::{Vertex, VertexOutput, decompress_vertex};
@if(!PREPASS_PIPELINE) import bevy_pbr::render::mesh_view_bindings::globals;
// The prepass view bind group holds the globals at binding 1 (the main pass at 11).
@if(PREPASS_PIPELINE) @group(0) @binding(1) var<uniform> globals: Globals;

// How far the top of a fully bending plant (a bush) leans along the wind for a push of 1, as a
// share of its height [design: about 20 % of a bush's height in a gust of a usual breeze
// (strength 0.2, push about 0.27), about half in a storm's (0.7, push about 0.7); tree.wesl's
// shrubs alike]. A stiffer plant takes its stiffness of it (model/plant.rs `STIFF_HEIGHT`).
const LEAN: f32 = 0.7;
// The lean held under this share of the height however hard the push (grass.wesl `sway`).
const MOST: f32 = 0.9;
// A tree's own sway, as a share of its lean, along the wind and across it [tuned by eye].
const SWAY_ALONG: f32 = 0.35;
const SWAY_ACROSS: f32 = 0.2;
// How far leaves swing about the point they are held at, as a share of their distance from it
// (about radians), at a push of 1 in a mean gust [tuned by eye]: a whole head's nod, a leaf's
// own ripple, and how far the wind streams them.
const NOD: f32 = 0.09;
const RIPPLE: f32 = 0.13;
const STREAM: f32 = 0.10;
// Ripples to a turn of the way a leaf points: neighbours move one after the other, the two sides
// of a head apart.
const RIPPLES: f32 = 0.55;
// The distance the gust is read as from: too far for the ripples (tree.wesl `GUST_FROM`).
const GUST_FROM: f32 = 5000.0;
// Speeds (rad/s) [tuned by eye]: a head's nod, and the ripple's slow one in a lull and quick one
// in a strong gust.
const NOD_SPEED: f32 = 3.1;
const RIPPLE_SLOW: f32 = 5.3;
const RIPPLE_QUICK: f32 = 9.7;

// Whether the plants move at all: the shared field on in that frame (Advanced weather) and some
// wind.
fn bending(on: f32, wind: vec4<f32>) -> bool {
    return on > 0.5 && wind.w > 0.0;
}

// World-space offset of a vertex of the plant shape placed by `world_from_local`: `bend` its
// UV_1, `leaf` and `root` its own attributes, `carried` how far the gusts have been carried.
fn plant_offset(world_from_local: mat4x4<f32>, bend: vec2<f32>, leaf: vec4<f32>, root: vec4<f32>, wind: vec4<f32>, carried: vec2<f32>, time: f32) -> vec3<f32> {
    let weight = abs(bend.x);
    let scale = length(world_from_local[0].xyz);
    let lever = max(bend.y, 0.0) * scale;
    let place = (world_from_local * vec4<f32>(root.xyz, 1.0)).xz;
    let gust = nvf_wind_gust(place, carried, wind.w, GUST_FROM);
    let push = nvf_wind_push(wind.w, gust);
    let side = vec3<f32>(-wind.z, 0.0, wind.x);
    var lean = vec2<f32>(LEAN * push * weight, 0.0);
    if root.w > 0.0 {
        let sway = nvf_tree_sway(place, root.w * scale, time);
        lean = lean.x * vec2<f32>(1.0 + SWAY_ALONG * sway.x, SWAY_ACROSS * sway.y);
    }
    // Bent, not stretched: the vertex keeps its distance from the foot.
    let across = lever * lean / sqrt(1.0 + dot(lean, lean) / (MOST * MOST));
    let drop = lever - sqrt(max(lever * lever - dot(across, across), 0.0));
    var offset = wind.xyz * across.x + side * across.y - vec3<f32>(0.0, drop, 0.0);
    if leaf.w >= 0.0 {
        offset += swing(world_from_local, leaf, wind, side, gust, push, time);
    }
    return offset;
}

// How far a leaf's vertex swings about the point it is held at: turned about it, its distance
// kept. The head's nod has one phase for all its leaves; the ripple's phase runs over the way
// they point, smoothly, so a spike moves whole and apart from its neighbours.
fn swing(world_from_local: mat4x4<f32>, leaf: vec4<f32>, wind: vec4<f32>, side: vec3<f32>, gust: f32, push: f32, time: f32) -> vec3<f32> {
    let reach = length(leaf.xyz);
    if reach < 1e-3 {
        return vec3<f32>(0.0);
    }
    let points = leaf.xyz / reach;
    let arm = (world_from_local * vec4<f32>(leaf.xyz, 0.0)).xyz;
    let tau = 6.2831853;
    // The tree's place sets its heads' beats apart from the next tree's.
    let beat = fract(leaf.w + dot(world_from_local[3].xz, vec2<f32>(0.0071, 0.0113)));
    let nod = vec2<f32>(sin(NOD_SPEED * time + tau * beat), sin(0.77 * NOD_SPEED * time + tau * fract(1.7 * beat + 0.2)));
    let turn = RIPPLES * vec2<f32>(dot(points, vec3<f32>(0.9, 0.5, 1.1)), dot(points, vec3<f32>(-0.6, 1.2, 0.7)));
    let slow = sin(RIPPLE_SLOW * time + tau * (beat + turn));
    let quick = sin(RIPPLE_QUICK * time + tau * (1.3 * beat + 1.2 * turn.yx));
    let ripple = mix(slow, quick, gust);
    let wide = push * (0.5 + gust);
    let along = wide * (NOD * nod.x + RIPPLE * ripple.x) + STREAM * push;
    let over = wide * (NOD * 0.6 * nod.y + RIPPLE * 0.6 * ripple.y);
    let up = wide * RIPPLE * 0.5 * (ripple.x - ripple.y);
    let far = length(arm);
    let moved = arm + far * (wind.xyz * along + side * over + vec3<f32>(0.0, up, 0.0));
    return moved * (far / max(length(moved), 1e-6)) - arm;
}

// The local wind (wind_field.wesl; local_wind.rs: a shot, a blast, a swing, a creature going by):
// where a vertex standing at `placed` and moved by `bent` (the weather's wind; nothing in a calm)
// is moved to by the push at its place, by the share of the bend it takes (`bend.x`: the foot and
// rigid wood stand), bent and not stretched. Called only while a source is alive (the caller's one
// uniform test), in a calm too. The frame before is given this frame's table: a source's own
// coming and going is not in the motion vectors.
fn plant_local(world_from_local: mat4x4<f32>, placed: vec3<f32>, bent: vec3<f32>, bend: vec2<f32>) -> vec3<f32> {
    let push = nvf_local_wind_offset(globals.nvf_local_wind_info, globals.nvf_local_wind, placed);
    let lever = max(bend.y, 0.0) * length(world_from_local[0].xyz);
    return nvf_local_wind_bend(bent, push.xz * abs(bend.x), lever);
}

@vertex
fn vertex(vertex_no_morph: Vertex, @location(9) plant_leaf: vec4<f32>, @location(10) plant_root: vec4<f32>) -> VertexOutput {
    var out: VertexOutput;
    let v = decompress_vertex(vertex_no_morph, vertex_no_morph.instance_index);
    let world_from_local = mesh_functions::get_world_from_local(vertex_no_morph.instance_index);
    out.world_position = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(v.position, 1.0));
    @if(VERTEX_UVS_B) {
        let wind = globals.nvf_wind;
        let placed = out.world_position.xyz;
        if bending(globals.nvf_weather.x, wind) {
            let base = out.world_position.xyz;
            out.world_position = vec4<f32>(base + plant_offset(world_from_local, v.uv_b, plant_leaf, plant_root, wind, globals.nvf_drift.xy, globals.time), 1.0);
        }
        if globals.nvf_local_wind_info.x > 0.0 {
            out.world_position = vec4<f32>(placed + plant_local(world_from_local, placed, out.world_position.xyz - placed, v.uv_b), 1.0);
        }
    }
    out.position = position_world_to_clip(out.world_position.xyz);
    @if(PREPASS_PIPELINE && UNCLIPPED_DEPTH_ORTHO_EMULATION) {
        out.unclipped_depth = out.position.z;
        out.position.z = min(out.position.z, 1.0);
    }

    @if(VERTEX_UVS_A) out.uv = v.uv;
    @if(VERTEX_UVS_B) out.uv_b = v.uv_b;

    // Normals as Bevy's stage gives them: the bend is too gentle to shade.
    @if(!PREPASS_PIPELINE && VERTEX_NORMALS) out.world_normal = mesh_functions::mesh_normal_local_to_world(v.normal, vertex_no_morph.instance_index);
    @if(!PREPASS_PIPELINE && VERTEX_TANGENTS) out.world_tangent = mesh_functions::mesh_tangent_local_to_world(world_from_local, v.tangent, vertex_no_morph.instance_index);
    @if(PREPASS_PIPELINE && NORMAL_PREPASS_OR_DEFERRED_PREPASS && VERTEX_NORMALS) out.world_normal = mesh_functions::mesh_normal_local_to_world(v.normal, vertex_no_morph.instance_index);
    @if(PREPASS_PIPELINE && NORMAL_PREPASS_OR_DEFERRED_PREPASS && VERTEX_TANGENTS) out.world_tangent = mesh_functions::mesh_tangent_local_to_world(world_from_local, v.tangent, vertex_no_morph.instance_index);

    @if(VERTEX_COLORS) out.color = v.color;

    // Where the vertex was the frame before: its place then, bent by that frame's wind.
    @if(PREPASS_PIPELINE && MOTION_VECTOR_PREPASS) {
        let previous_model = mesh_functions::get_previous_world_from_local(vertex_no_morph.instance_index);
        var previous_world = mesh_functions::mesh_position_local_to_world(previous_model, vec4<f32>(v.position, 1.0));
        @if(VERTEX_UVS_B) {
            let previous_wind = globals.nvf_previous_wind;
            let previous_placed = previous_world.xyz;
            if bending(globals.nvf_weather.z, previous_wind) {
                let previous_time_unwrapped = globals.time - globals.delta_time;
                let previous_time = select(previous_time_unwrapped, previous_time_unwrapped + 3600.0, previous_time_unwrapped < 0.0);
                let previous_base = previous_world.xyz;
                previous_world = vec4<f32>(previous_base + plant_offset(previous_model, v.uv_b, plant_leaf, plant_root, previous_wind, globals.nvf_drift.zw, previous_time), 1.0);
            }
            if globals.nvf_local_wind_info.x > 0.0 {
                previous_world = vec4<f32>(previous_placed + plant_local(previous_model, previous_placed, previous_world.xyz - previous_placed, v.uv_b), 1.0);
            }
        }
        out.previous_world_position = previous_world;
    }

    @if(VERTEX_OUTPUT_INSTANCE_INDEX) out.instance_index = vertex_no_morph.instance_index;
    @if(VISIBILITY_RANGE_DITHER) out.visibility_range_dither = mesh_functions::get_visibility_range_dither_level(
        vertex_no_morph.instance_index, world_from_local[3]);
    return out;
}
