// The gear in hand wet by the rain (gear_wet.rs; docs/design/weather-wind.md): the weapon held in
// first person and the Pip-Boy take a film, drops on what faces up and streaks running down their
// sides; the arms' skin and sleeves a light film. Imported by nvf_assets nif_material.wesl under
// NVF_GEAR_WET, which only the main pass of first-person shapes has, and applied there to the
// colour, roughness and normal the lighting takes [design; the split into a film, drops on top and
// streaks on the sides, drops that come and go on clocks of their own, and gravity choosing which
// way the water runs follow Weick and Zhou, "Simulating Tropical Weather in Far Cry 6", GDC 2022,
// slides 44 and 48-50; no code or numbers taken]. The Pip-Boy's screen, drawn unlit, takes the
// same drops and beads on its glass another way (`nvf_gear_screen`, under PIPBOY_SCREEN there):
// they bend the look at the picture under them [design].
//
// No bindings: the caller hands in what it has. Places are Bevy world (y up), lengths world units.
// The patterns are laid on the gear itself (its model's axes, or a skinned part's texture
// coordinates scaled to world units), never on the screen or the world, so they stay on the gun
// as the player turns; gravity, in the world, picks where drops sit and which way streaks run.

// gear_wet.rs TAG_BASE and Kind: the mesh tag a wet part carries.
const NVF_GEAR_TAG_BASE: u32 = 0x47570000u;
const NVF_GEAR_WEAPON: u32 = 1u;
const NVF_GEAR_PIPBOY: u32 = 2u;
const NVF_GEAR_SKIN: u32 = 3u;

// The film [design]: a porous surface (rough, not metal) loses up to DARKEN of its colour at full
// film; a sealed one goes to SEALED_ROUGH, a porous one keeps POROUS_KEEP of its roughness; no
// surface gets rougher than it was dry. Porosity runs from POROUS_FROM to POROUS_TO in roughness.
const NVF_GEAR_DARKEN: f32 = 0.4;
const NVF_GEAR_POROUS_FROM: f32 = 0.35;
const NVF_GEAR_POROUS_TO: f32 = 0.85;
const NVF_GEAR_SEALED_ROUGH: f32 = 0.2;
const NVF_GEAR_POROUS_KEEP: f32 = 0.7;
// Standing water (a drop, a streak) [design].
const NVF_GEAR_DROP_ROUGH: f32 = 0.08;
// Drops: two layers of cells this wide, a drop's radius a share of its cell, the normal's lean at
// its rim, the share of cells that ever hold one [design: drops of about 3 to 8 mm].
const NVF_GEAR_DROP_CELL: f32 = 0.9;
const NVF_GEAR_DROP_CELL_FINE: f32 = 0.55;
const NVF_GEAR_DROP_SMALL: f32 = 0.12;
const NVF_GEAR_DROP_LARGE: f32 = 0.32;
const NVF_GEAR_DROP_TILT: f32 = 0.7;
const NVF_GEAR_DROP_SHARE: f32 = 0.75;
// A drop or a streak narrower than PX_FROM view pixels is not drawn, wider than PX_TO in full:
// faded by its size on the screen instead of filtered, so nothing sparkles [design].
const NVF_GEAR_PX_FROM: f32 = 0.75;
const NVF_GEAR_PX_TO: f32 = 2.0;
// A drop's life turns a whole number of times, TURNS to TURNS + TURNS_SPAN - 1, while the clock
// runs once round DROP_WRAP (gear_wet.rs), so the clock's wrap shows nothing.
const NVF_GEAR_DROP_WRAP: f32 = 256.0;
const NVF_GEAR_DROP_TURNS: u32 = 16u;
const NVF_GEAR_DROP_TURNS_SPAN: u32 = 32u;
// Running beads: once the drops pass RUN_FROM (more columns joining up to RUN_FROM + RUN_SPREAD),
// a bead runs down each steep face in a share RUN_SHARE of columns RUN_COLUMN wide, one every
// RUN_PERIOD units down a column, a dome of radius RUN_RADIUS to RUN_RADIUS_LARGE stretched
// RUN_STRETCH along its fall (about 2 to 3.5 mm: some 8 to 14 pixels across at arm's length at
// 1706x960, fewer drawn pixels under an upscaler), leaving a trail RUN_TRAIL long, RUN_TRAIL_WIDTH
// of its radius wide at the bead and thinning to nothing. Faces steeper than RUN_FAST run at full
// speed, shallower ones down to RUN_STEEP_FROM at half; flatter faces keep their drops. The
// normal leans RUN_TILT at a bead's rim and STREAK_TILT at a trail's edge [design].
const NVF_GEAR_RUN_FROM: f32 = 0.4;
const NVF_GEAR_RUN_SPREAD: f32 = 0.35;
const NVF_GEAR_RUN_SHARE: f32 = 0.5;
const NVF_GEAR_RUN_COLUMN: f32 = 1.1;
const NVF_GEAR_RUN_PERIOD: f32 = 12.0;
const NVF_GEAR_RUN_RADIUS: f32 = 0.14;
const NVF_GEAR_RUN_RADIUS_LARGE: f32 = 0.24;
const NVF_GEAR_RUN_STRETCH: f32 = 1.35;
const NVF_GEAR_RUN_TRAIL: f32 = 3.5;
const NVF_GEAR_RUN_TRAIL_WIDTH: f32 = 0.3;
const NVF_GEAR_RUN_TILT: f32 = 0.8;
const NVF_GEAR_RUN_STEEP_FROM: f32 = 0.35;
const NVF_GEAR_RUN_FAST: f32 = 0.75;
const NVF_GEAR_STREAK_TILT: f32 = 0.45;
// A run turns 2 x (RUN_TURNS .. RUN_TURNS + RUN_TURNS_SPAN - 1) times while the clock runs once
// round STREAK_WRAP (gear_wet.rs): an even count, so the half speed turns whole too.
const NVF_GEAR_STREAK_WRAP: f32 = 64.0;
const NVF_GEAR_RUN_TURNS: u32 = 8u;
const NVF_GEAR_RUN_TURNS_SPAN: u32 = 12u;
// Where water stands its own reflection is sharp but weak (about 2%); a strongly reflecting
// surface under it (a metal, a legacy environment mask's raised F0) keeps STRONG_KEEP of its own
// roughness instead of the water's, its F0 counted strong from STRONG_FROM to STRONG_TO. Without
// it a small bead on a chrome-masked part mirrors the sun as a white patch [design].
const NVF_GEAR_STRONG_FROM: f32 = 0.08;
const NVF_GEAR_STRONG_TO: f32 = 0.3;
const NVF_GEAR_STRONG_KEEP: f32 = 0.75;
// What makes a bead read on any surface, sealed metal included, where the lighting has no sharp
// sky to reflect (an unauthored material under Physical lighting reads the sky's diffuse light
// along its reflection): its rim, bending the light through the water, darkens the surface by
// RIM_DARK, and its cap, facing the sky, is lit as a surface at least CAP_GREY bright, by
// CAP_SHARE [design: an NVForever approximation; believable over exact].
const NVF_GEAR_RIM_DARK: f32 = 0.45;
const NVF_GEAR_CAP_GREY: f32 = 0.16;
const NVF_GEAR_CAP_SHARE: f32 = 0.6;
// The test view (gear_wet.rs `View`, in the clock vector's w): 1 the kind, 2 the pattern's cells,
// 3 the standing water.
const NVF_GEAR_VIEW_KIND: u32 = 1u;
const NVF_GEAR_VIEW_CELLS: u32 = 2u;
const NVF_GEAR_VIEW_WATER: u32 = 3u;
// Texels glowing this much (the brightest channel of the emitted light) are left dry, fading in
// from GLOW_FROM [design].
const NVF_GEAR_GLOW_FROM: f32 = 0.02;
const NVF_GEAR_GLOW_TO: f32 = 0.15;
// The Pip-Boy's screen glass (`nvf_gear_screen`; the Droplets on the Pip-Boy screen row,
// gear_wet.rs `screen_glass`) [design, NVForever's own]. The picture's canvas is taken GLASS_SPAN
// pattern units wide [hypothesis: a screen about 8 to 9 cm wide at 70 units a metre], its texels
// square on the glass. A drop bends the look at the picture toward its own middle by at most
// GLASS_BEND of its cell (no more than DROP_SMALL, a drop's least radius, so the picture under a
// drop is magnified and never turned over), a run's bead by at most RUN_RADIUS; the whole bend is
// held to GLASS_BEND_MAX units. A drop's rim takes GLASS_RIM_DARK of the picture's light, and a
// glint GLASS_GLINT bright (linear) sits GLASS_GLINT_AT of the way out on its upper side,
// fading from GLASS_GLINT_FROM to GLASS_GLINT_TO (squared shares of the radius). The runs' amount
// 0..1 is laid over RUN_FROM..1 of `nvf_gear_runs`' own, so the first column joins as it leaves 0.
const NVF_GEAR_GLASS_SPAN: f32 = 6.0;
const NVF_GEAR_GLASS_BEND: f32 = 0.1;
const NVF_GEAR_GLASS_BEND_MAX: f32 = 0.08;
const NVF_GEAR_GLASS_RIM_DARK: f32 = 0.35;
const NVF_GEAR_GLASS_GLINT: f32 = 0.12;
const NVF_GEAR_GLASS_GLINT_AT: f32 = 0.45;
const NVF_GEAR_GLASS_GLINT_FROM: f32 = 0.02;
const NVF_GEAR_GLASS_GLINT_TO: f32 = 0.07;
const NVF_GEAR_GLASS_SEED: u32 = 21u;

// A skinned part's texture coordinates and their change across a view pixel (taken by the caller
// in uniform control flow).
struct NvfGearUv {
    uv: vec2<f32>,
    dp_dx: vec3<f32>,
    dp_dy: vec3<f32>,
    duv_dx: vec2<f32>,
    duv_dy: vec2<f32>,
}

// Where the fragment is: its place, its face's normal (world, toward the viewer's side), the
// mesh's transforms, the texture frame, and the world units a view pixel covers there.
struct NvfGearPlace {
    world: vec3<f32>,
    normal: vec3<f32>,
    world_from_local: mat4x4<f32>,
    local_from_world: mat4x4<f32>,
    uv: NvfGearUv,
    footprint: f32,
}

// What the lighting takes: base colour (linear), perceptual roughness, metallic, the normal, the
// emitted light (read only, to leave glowing texels alone) and the surface's dry F0 (its
// strongest channel; read only); `water` is 0 handed in, and handed back as the standing water
// (a drop, a running bead or its trail) 0..1, so the caller can let the view's reflection cube in
// there.
struct NvfGearLit {
    base: vec3<f32>,
    rough: f32,
    metallic: f32,
    n: vec3<f32>,
    glow: vec3<f32>,
    f0: f32,
    water: f32,
}

// The plane a pattern is laid in: q the place in world units, fixed on the gear; t1, t2 the world
// directions q.x and q.y grow along; ok 0 where there is none.
struct NvfGearFrame {
    q: vec2<f32>,
    t1: vec3<f32>,
    t2: vec3<f32>,
    ok: f32,
}

// The water on the Pip-Boy's screen glass at a fragment (`nvf_gear_screen`): `bend` what to add
// to the picture's texture coordinates (the look through the water, bent toward its middle),
// `water` how much stands there 0..1, `rim` its dark edge and `glint` its bright spot, 0..1 each.
// All 0 outside water.
struct NvfGearGlass {
    bend: vec2<f32>,
    water: f32,
    rim: f32,
    glint: f32,
}

// The kind of gear a mesh tag marks, 0 for none.
fn nvf_gear_kind(tag: u32) -> u32 {
    let kind = tag & 0xffffu;
    let ours = (tag & 0xffff0000u) == NVF_GEAR_TAG_BASE;
    return select(0u, kind, ours && kind >= NVF_GEAR_WEAPON && kind <= NVF_GEAR_SKIN);
}

// The film and the drops of `kind` (globals.wesl nvf_gear, nvf_gear_clock), each 0..1.
fn nvf_gear_amounts(kind: u32, gear: vec4<f32>, clock: vec4<f32>) -> vec2<f32> {
    var a = vec2<f32>(0.0, 0.0);
    if kind == NVF_GEAR_WEAPON {
        a = gear.xy;
    } else if kind == NVF_GEAR_PIPBOY {
        a = gear.zw;
    } else if kind == NVF_GEAR_SKIN {
        a = vec2<f32>(clock.z, 0.0);
    }
    return clamp(a, vec2<f32>(0.0), vec2<f32>(1.0));
}

fn nvf_gear_mix(v: u32) -> u32 {
    var h = v ^ (v >> 16u);
    h = h * 0x7feb352du;
    h = h ^ (h >> 15u);
    h = h * 0x846ca68bu;
    return h ^ (h >> 16u);
}

// Four values in 0..1 for cell `c` of the pattern `seed`.
fn nvf_gear_hash(c: vec2<i32>, seed: u32) -> vec4<f32> {
    let a = nvf_gear_mix((bitcast<u32>(c.x) * 1597334677u) ^ nvf_gear_mix(bitcast<u32>(c.y) ^ (seed * 2654435761u)));
    let b = nvf_gear_mix(a ^ 0x9e3779b9u);
    let d = nvf_gear_mix(b ^ 0x85ebca6bu);
    let e = nvf_gear_mix(d ^ 0xc2b2ae35u);
    return vec4<f32>(vec4<u32>(a, b, d, e) >> vec4<u32>(8u)) * (1.0 / 16777216.0);
}

// A porous share 0..1: rough surfaces soak water up, metals less so.
fn nvf_gear_porosity(rough: f32, metallic: f32) -> f32 {
    return smoothstep(NVF_GEAR_POROUS_FROM, NVF_GEAR_POROUS_TO, rough) * (1.0 - 0.5 * clamp(metallic, 0.0, 1.0));
}

// The film `w` on a surface: rgb the colour, a the roughness.
fn nvf_gear_film(base: vec3<f32>, rough: f32, metallic: f32, w: f32) -> vec4<f32> {
    let p = nvf_gear_porosity(rough, metallic);
    let dark = 1.0 - NVF_GEAR_DARKEN * w * p * (1.0 - clamp(metallic, 0.0, 1.0));
    let goal = mix(NVF_GEAR_SEALED_ROUGH, rough * NVF_GEAR_POROUS_KEEP, p);
    return vec4<f32>(base * dark, min(rough, mix(rough, goal, w)));
}

// A rigid part's frame: the plane of the model axis nearest its face's normal, in the model's own
// space, scaled to world units.
fn nvf_gear_model_frame(place: NvfGearPlace) -> NvfGearFrame {
    let m = mat3x3<f32>(place.world_from_local[0].xyz, place.world_from_local[1].xyz, place.world_from_local[2].xyz);
    let lp = (place.local_from_world * vec4<f32>(place.world, 1.0)).xyz;
    let n = abs(transpose(m) * place.normal);
    var q = lp.xy;
    var e1 = vec3<f32>(1.0, 0.0, 0.0);
    var e2 = vec3<f32>(0.0, 1.0, 0.0);
    if n.x >= n.y && n.x >= n.z {
        q = lp.yz;
        e1 = vec3<f32>(0.0, 1.0, 0.0);
        e2 = vec3<f32>(0.0, 0.0, 1.0);
    } else if n.y >= n.z {
        q = lp.zx;
        e1 = vec3<f32>(0.0, 0.0, 1.0);
        e2 = vec3<f32>(1.0, 0.0, 0.0);
    }
    let w1 = m * e1;
    let w2 = m * e2;
    let s1 = length(w1);
    let s2 = length(w2);
    let ok = s1 > 1.0e-6 && s2 > 1.0e-6;
    return NvfGearFrame(q * vec2<f32>(s1, s2), w1 / max(s1, 1.0e-6), w2 / max(s2, 1.0e-6), select(0.0, 1.0, ok));
}

// A skinned part's frame (the Pip-Boy, posed by the arm's bones every frame, so its model space is
// not the drawn one): its texture coordinates, scaled to world units by how far the surface runs
// per unit of each, that scale rounded to a power of two so it holds still over a face.
fn nvf_gear_uv_frame(t: NvfGearUv) -> NvfGearFrame {
    let empty = NvfGearFrame(vec2<f32>(0.0), vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), 0.0);
    let det = t.duv_dx.x * t.duv_dy.y - t.duv_dx.y * t.duv_dy.x;
    if !(abs(det) > 1.0e-14) {
        return empty;
    }
    let dp_du = (t.dp_dx * t.duv_dy.y - t.dp_dy * t.duv_dx.y) / det;
    let dp_dv = (t.dp_dy * t.duv_dx.x - t.dp_dx * t.duv_dy.x) / det;
    let su = length(dp_du);
    let sv = length(dp_dv);
    if !(su > 1.0e-6 && sv > 1.0e-6 && su < 1.0e6 && sv < 1.0e6) {
        return empty;
    }
    let steps = exp2(round(log2(vec2<f32>(su, sv))));
    return NvfGearFrame(t.uv * steps, dp_du / su, dp_dv / sv, 1.0);
}

// One layer of drops at `q`: xy the normal's lean (in q's axes), z how much water stands there,
// w how far out from the drop's middle (0 middle, 1 rim and beyond).
// Each cell may hold a drop of its own size and place; it comes, stays and goes on its own turn of
// `clock`, and fewer cells hold one as `amount` falls.
fn nvf_gear_drops(q: vec2<f32>, cell: f32, seed: u32, amount: f32, clock: f32, footprint: f32) -> vec4<f32> {
    let g = q / cell;
    let c = vec2<i32>(floor(g));
    let f = g - floor(g);
    let h = nvf_gear_hash(c, seed);
    let k = nvf_gear_hash(c, seed + 7u);
    let radius = mix(NVF_GEAR_DROP_SMALL, NVF_GEAR_DROP_LARGE, h.x);
    let centre = vec2<f32>(radius) + (1.0 - 2.0 * radius) * h.yz;
    let d = (f - centre) / radius;
    let r2 = dot(d, d);
    let turns = f32(NVF_GEAR_DROP_TURNS + u32(h.w * f32(NVF_GEAR_DROP_TURNS_SPAN)));
    let life = fract(clock * turns / NVF_GEAR_DROP_WRAP + k.x);
    let shown = smoothstep(0.0, 0.06, life) * (1.0 - smoothstep(0.7, 1.0, life));
    let here = select(0.0, smoothstep(k.y * 0.9, k.y * 0.9 + 0.1, amount), k.z < NVF_GEAR_DROP_SHARE);
    let px = radius * cell / max(footprint, 1.0e-6);
    let fade = smoothstep(NVF_GEAR_PX_FROM, NVF_GEAR_PX_TO, px);
    let edge = 1.0 - smoothstep(0.75, 1.0, sqrt(min(r2, 1.0)));
    let w = select(0.0, shown * here * fade * edge, r2 < 1.0);
    return vec4<f32>(d * (NVF_GEAR_DROP_TILT * w), w, sqrt(min(r2, 1.0)));
}

// Beads running down a steep face at `q` (world units on the gear), `down` world gravity in q's
// axes (its length the face's steepness: 0 flat, 1 upright): xy the normal's lean, z the water,
// w how far out from the bead's middle or the trail's line (0 middle, 1 edge and beyond).
// Each column holds one run every RUN_PERIOD units: a bead whose lowest point (the head) moves down
// as `clock` runs, and its thinning trail above it. They run along whichever of the plane's two
// fixed axes is nearer the fall, so they do not slide across the gun as it sways, and the other
// way up when the gun is turned over [design; gravity choosing the way water runs after Weick and
// Zhou, GDC 2022, slides 48-50; no code or numbers taken].
fn nvf_gear_runs(q: vec2<f32>, down: vec2<f32>, amount: f32, clock: f32, footprint: f32) -> vec4<f32> {
    let steep = max(abs(down.x), abs(down.y));
    if steep < NVF_GEAR_RUN_STEEP_FROM {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let along_x = abs(down.x) >= abs(down.y);
    let fall_sign = select(sign(down.y), sign(down.x), along_x);
    // How far down the face (growing downward) and across it, world units.
    let fall = select(q.y, q.x, along_x) * fall_sign;
    let across = select(q.x, q.y, along_x);
    let column = floor(across / NVF_GEAR_RUN_COLUMN);
    let h = nvf_gear_hash(vec2<i32>(i32(column), select(1, 2, along_x)), 11u);
    let k = nvf_gear_hash(vec2<i32>(i32(column), select(3, 4, along_x)), 13u);
    let radius = mix(NVF_GEAR_RUN_RADIUS, NVF_GEAR_RUN_RADIUS_LARGE, h.x);
    let tall = radius * NVF_GEAR_RUN_STRETCH;
    let dx = across - column * NVF_GEAR_RUN_COLUMN - mix(radius, NVF_GEAR_RUN_COLUMN - radius, h.y);
    let turns = f32(2u * (NVF_GEAR_RUN_TURNS + u32(h.z * f32(NVF_GEAR_RUN_TURNS_SPAN))));
    let speed = select(0.5, 1.0, steep >= NVF_GEAR_RUN_FAST);
    // Units above the run's head, 0..RUN_PERIOD; the head moves down as the clock runs.
    let behind = fract(clock * turns * speed / NVF_GEAR_STREAK_WRAP - fall / NVF_GEAR_RUN_PERIOD + h.w) * NVF_GEAR_RUN_PERIOD;
    // The bead: a dome from the head up to 2 x tall.
    let bead = vec2<f32>(dx / radius, (behind - tall) / tall);
    let r2 = dot(bead, bead);
    let bead_w = select(0.0, 1.0 - smoothstep(0.7, 1.0, sqrt(min(r2, 1.0))), r2 < 1.0);
    // The trail above the bead's middle, thinning to nothing over RUN_TRAIL.
    let up = behind - tall;
    let t = clamp(up / NVF_GEAR_RUN_TRAIL, 0.0, 1.0);
    let trail_half = radius * NVF_GEAR_RUN_TRAIL_WIDTH * (1.0 - t);
    let tx = dx / max(trail_half, 1.0e-4);
    let trail_w = select(0.0, 0.6 * (1.0 - t) * (1.0 - tx * tx), up > 0.0 && t < 1.0 && abs(tx) < 1.0);
    // Columns join as the drops grow past RUN_FROM; sized on the screen, not filtered.
    let joins = NVF_GEAR_RUN_FROM + NVF_GEAR_RUN_SPREAD * k.y;
    let here = select(0.0, smoothstep(joins, joins + 0.08, amount), k.x < NVF_GEAR_RUN_SHARE) * smoothstep(NVF_GEAR_RUN_STEEP_FROM, NVF_GEAR_RUN_STEEP_FROM + 0.15, steep);
    let wb = bead_w * here * smoothstep(NVF_GEAR_PX_FROM, NVF_GEAR_PX_TO, radius / max(footprint, 1.0e-6));
    let wt = trail_w * here * smoothstep(NVF_GEAR_PX_FROM, NVF_GEAR_PX_TO, 2.0 * radius * NVF_GEAR_RUN_TRAIL_WIDTH / max(footprint, 1.0e-6));
    // The lean: the bead's dome both ways, the trail's across only; up the face is against the fall.
    let lean_across = bead.x * NVF_GEAR_RUN_TILT * wb + clamp(tx, -1.0, 1.0) * NVF_GEAR_STREAK_TILT * wt;
    let lean_fall = -fall_sign * bead.y * NVF_GEAR_RUN_TILT * wb;
    let lean = select(vec2<f32>(lean_across, lean_fall), vec2<f32>(lean_fall, lean_across), along_x);
    return vec4<f32>(lean, max(wb, wt), select(min(abs(tx), 1.0), sqrt(min(r2, 1.0)), wb >= wt));
}

// The gear's wetness on what the lighting takes: the film (darker if porous, glossier if sealed,
// never rougher), then on the weapon and the Pip-Boy drops on faces turned up and beads running
// down the steep faces, leaning the normal and smoothing the surface where water stands (less on a
// strong reflector, whose own roughness mostly stays: STRONG_*), its rim darker and its cap lit
// (RIM_DARK, CAP_*) so a bead reads on sealed metal too. Glowing texels keep their look; the
// emitted light itself is never changed. `clocks`: x the drops', y the runs', w the test view
// (globals.wesl nvf_gear_clock; z, the arms' film, is read by `nvf_gear_amounts`).
fn nvf_gear_apply(kind: u32, amounts: vec2<f32>, clocks: vec4<f32>, lit: NvfGearLit, place: NvfGearPlace) -> NvfGearLit {
    var wet = lit;
    wet.water = 0.0;
    let test_view = u32(clamp(clocks.w, 0.0, 3.0) + 0.5);
    if test_view == NVF_GEAR_VIEW_KIND {
        // Red the weapon, green the Pip-Boy, blue the arms; matte, unbent.
        wet.base = select(select(vec3<f32>(0.1, 0.2, 1.0), vec3<f32>(0.1, 1.0, 0.2), kind == NVF_GEAR_PIPBOY), vec3<f32>(1.0, 0.1, 0.1), kind == NVF_GEAR_WEAPON);
        wet.rough = 1.0;
        return wet;
    }
    let glow = max(max(lit.glow.r, lit.glow.g), lit.glow.b);
    let keep = 1.0 - smoothstep(NVF_GEAR_GLOW_FROM, NVF_GEAR_GLOW_TO, glow);
    let film = amounts.x * keep;
    let drops = amounts.y * keep;
    let filmed = nvf_gear_film(lit.base, lit.rough, lit.metallic, film);
    wet.base = filmed.rgb;
    wet.rough = filmed.a;
    if kind == NVF_GEAR_SKIN || !(drops > 0.0) {
        return wet;
    }
    var frame = nvf_gear_model_frame(place);
    if kind == NVF_GEAR_PIPBOY {
        frame = nvf_gear_uv_frame(place.uv);
    }
    let n_len = length(place.normal);
    if test_view == NVF_GEAR_VIEW_CELLS {
        // The large drops' cells as a grey checker on the gear; magenta where there is no frame.
        let cell = vec2<i32>(floor(frame.q / NVF_GEAR_DROP_CELL));
        let odd = f32((cell.x + cell.y) & 1);
        wet.base = select(vec3<f32>(1.0, 0.0, 1.0), vec3<f32>(0.15 + 0.7 * odd), frame.ok > 0.0 && n_len > 1.0e-6);
        wet.rough = 1.0;
        return wet;
    }
    if frame.ok <= 0.0 || !(n_len > 1.0e-6) {
        return wet;
    }
    let up = place.normal.y / n_len;
    // Drops sit on faces turned up, a few beads on the sides; beads run down steep faces (their
    // own steepness test, by gravity in the pattern's plane).
    let top = smoothstep(0.2, 0.7, up);
    let side = 1.0 - smoothstep(0.55, 0.9, abs(up));
    let beads = max(top, 0.2 * side);
    let a = nvf_gear_drops(frame.q, NVF_GEAR_DROP_CELL, 1u, drops, clocks.x, place.footprint);
    let b = nvf_gear_drops(frame.q + vec2<f32>(0.37, 0.61), NVF_GEAR_DROP_CELL_FINE, 2u, drops, clocks.x, place.footprint);
    let s = nvf_gear_runs(frame.q, vec2<f32>(-frame.t1.y, -frame.t2.y), drops, clocks.y, place.footprint);
    let lean = (a.xy + b.xy) * beads + s.xy;
    let wa = a.z * beads;
    let wf = b.z * beads;
    let water = clamp(max(max(wa, wf), s.z), 0.0, 1.0);
    // How far out from its middle the water that stands most here is.
    var out_r = s.w;
    var most = s.z;
    if wa > most {
        out_r = a.w;
        most = wa;
    }
    if wf > most {
        out_r = b.w;
    }
    let n = lit.n + frame.t1 * lean.x + frame.t2 * lean.y;
    wet.n = select(lit.n, normalize(n), dot(n, n) > 1.0e-8);
    let strong = smoothstep(NVF_GEAR_STRONG_FROM, NVF_GEAR_STRONG_TO, lit.f0);
    let water_rough = mix(NVF_GEAR_DROP_ROUGH, max(NVF_GEAR_DROP_ROUGH, lit.rough * NVF_GEAR_STRONG_KEEP), strong);
    wet.rough = min(wet.rough, mix(wet.rough, water_rough, water));
    let p = nvf_gear_porosity(lit.rough, lit.metallic);
    wet.base = wet.base * (1.0 - 0.5 * NVF_GEAR_DARKEN * water * p * (1.0 - clamp(lit.metallic, 0.0, 1.0)));
    // The bead's own look, on any surface: a darker rim, a lit cap.
    let rim = water * smoothstep(0.55, 0.9, out_r);
    let cap = water * (1.0 - smoothstep(0.15, 0.6, out_r));
    wet.base = wet.base * (1.0 - NVF_GEAR_RIM_DARK * rim);
    wet.base = mix(wet.base, max(wet.base, vec3<f32>(NVF_GEAR_CAP_GREY)), NVF_GEAR_CAP_SHARE * cap);
    wet.water = water;
    if test_view == NVF_GEAR_VIEW_WATER {
        wet.base = vec3<f32>(water);
        wet.rough = 1.0;
        wet.n = lit.n;
    }
    return wet;
}

// The water on the Pip-Boy's screen glass (the Droplets on the Pip-Boy screen row; globals.wesl
// `nvf_gear_screen`, gear_wet.rs `screen_glass`): drops and running beads laid on the picture's
// own texture coordinates `t` (taken by the caller in uniform control flow, with their change
// and the world place's across a view pixel), by the gear's own drop and run patterns. `canvas`:
// the picture's share of its texture (nif_material.wesl `pipboy_picture`), `texels` the
// texture's size; `amounts`: x the drops, y the runs, 0..1 each; `clocks`: globals.wesl
// nvf_gear_clock (x the drops', y the runs'). The screen is drawn unlit, so the water cannot
// show by the lighting as it does on the casing: instead the look at the picture is bent through
// each drop as through a lens (its normal's lean times its thickness, a dome: nothing at the
// middle, most part-way out, nothing at the rim, so the picture does not tear), its rim is
// darker and a glint sits on its upper side (`nvf_gear_screen_look`). Gravity, through the
// texture frame, says which way the beads run and where the upper side is; drops cling to the
// glass whichever way it is turned [design: an NVForever approximation, believable over exact;
// no texture read here, no loop].
fn nvf_gear_screen(t: NvfGearUv, canvas: vec2<f32>, texels: vec2<f32>, amounts: vec2<f32>, clocks: vec4<f32>) -> NvfGearGlass {
    let dry = NvfGearGlass(vec2<f32>(0.0), 0.0, 0.0, 0.0);
    let drops = clamp(amounts.x, 0.0, 1.0);
    let runs = clamp(amounts.y, 0.0, 1.0);
    if !(drops + runs > 0.0) {
        return dry;
    }
    // Pattern units a unit of each texture coordinate: the canvas GLASS_SPAN wide, texels square.
    let per_uv = max(texels, vec2<f32>(1.0)) * (NVF_GEAR_GLASS_SPAN / max(canvas.x * texels.x, 1.0));
    let q = t.uv * per_uv;
    let footprint = max(length(t.duv_dx * per_uv), length(t.duv_dy * per_uv));
    let frame = nvf_gear_uv_frame(t);
    let down = vec2<f32>(-frame.t1.y, -frame.t2.y) * frame.ok;
    let a = nvf_gear_drops(q, NVF_GEAR_DROP_CELL, NVF_GEAR_GLASS_SEED, drops, clocks.x, footprint);
    let b = nvf_gear_drops(q + vec2<f32>(0.37, 0.61), NVF_GEAR_DROP_CELL_FINE, NVF_GEAR_GLASS_SEED + 1u, drops, clocks.x, footprint);
    let run_amount = select(0.0, mix(NVF_GEAR_RUN_FROM, 1.0, runs), runs > 0.0);
    let s = nvf_gear_runs(q, down, run_amount, clocks.y, footprint);
    let water = clamp(max(max(a.z, b.z), s.z), 0.0, 1.0);
    if !(water > 0.0) {
        return dry;
    }
    // The lens: each piece's lean (outward from its middle, 0 at its faded rim) times its dome.
    let lens_a = a.xy * ((1.0 - a.w * a.w) * NVF_GEAR_DROP_CELL * NVF_GEAR_GLASS_BEND / NVF_GEAR_DROP_TILT);
    let lens_b = b.xy * ((1.0 - b.w * b.w) * NVF_GEAR_DROP_CELL_FINE * NVF_GEAR_GLASS_BEND / NVF_GEAR_DROP_TILT);
    let lens_s = s.xy * ((1.0 - s.w * s.w) * NVF_GEAR_RUN_RADIUS / NVF_GEAR_RUN_TILT);
    let lens = clamp(lens_a + lens_b + lens_s, vec2<f32>(-NVF_GEAR_GLASS_BEND_MAX), vec2<f32>(NVF_GEAR_GLASS_BEND_MAX));
    // The water that stands most here: where in it the fragment is (its middle 0, its rim 1).
    var out_at = s.xy / max(NVF_GEAR_RUN_TILT * s.z, 1.0e-4);
    var out_r = s.w;
    var most = s.z;
    if a.z > most {
        out_at = a.xy / max(NVF_GEAR_DROP_TILT * a.z, 1.0e-4);
        out_r = a.w;
        most = a.z;
    }
    if b.z > most {
        out_at = b.xy / max(NVF_GEAR_DROP_TILT * b.z, 1.0e-4);
        out_r = b.w;
    }
    // The upper side: against the fall; the picture's own top (its v grows downward) counts a
    // little, so glass lying flat still has one.
    let sky = vec2<f32>(0.0, -0.3) - down;
    let sky_len = length(sky);
    let toward = select(vec2<f32>(0.0, -1.0), sky / max(sky_len, 1.0e-4), sky_len > 1.0e-4);
    let from_glint = out_at - toward * NVF_GEAR_GLASS_GLINT_AT;
    let rim = water * smoothstep(0.55, 0.9, out_r);
    let glint = water * (1.0 - smoothstep(NVF_GEAR_GLASS_GLINT_FROM, NVF_GEAR_GLASS_GLINT_TO, dot(from_glint, from_glint)));
    return NvfGearGlass(-lens / per_uv, water, rim, glint);
}

// The screen's picture `picture` (linear, as `pipboy_picture` made it at the bent coordinates)
// with the water's own look on it: the rim darker, the glint added. Unchanged where no water is.
fn nvf_gear_screen_look(picture: vec3<f32>, glass: NvfGearGlass) -> vec3<f32> {
    return picture * (1.0 - NVF_GEAR_GLASS_RIM_DARK * glass.rim) + vec3<f32>(NVF_GEAR_GLASS_GLINT * glass.glint);
}
