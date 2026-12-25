// Small sprites the ground itself asks for (ground_spawn.rs; the Advanced weather row
// `ground-effects`): a loose swarm of dark specks over growth on a warm calm day, a few flat
// flecks of litter lifted and carried downwind, low streaks of sand skating along dry bare ground
// in wind. One instanced draw: an instance is one entry of the table (a probe's place and one
// kind there, ground_fx.rs `Site`), its vertices PER_KIND quads pulled by index, no vertex buffer
// and no texture. Every sprite's whole motion is worked out here from the entry's place and seed,
// the sprite's index, the clock and the wind: each loops on a life of its own, a whole number of
// which fit the clock's wrap, fades in and out, and takes a new path each time round. Shapes are
// drawn in the fragment stage: a soft dot, a thin tumbling fleck, a stretched soft streak. Unlit:
// a tint times the light all about (the fog colour, as the rain's spray takes it), back to the fog
// colour with distance. Entries `ground_spawn_vertex`, `ground_spawn_fragment`.
// An engineering choice of NVForever's own, not the original game's [design]: every number here
// is a start value chosen, not measured.

import nvforever::wind_field::nvf_wind_gust;
import nvforever::wind_field::nvf_local_wind_air;

struct Spawn {
    // Clip space from world offsets about the camera (the view's jittered projection and its
    // rotation; no translation).
    clip_from_local: mat4x4<f32>,
    // xyz: the camera's place in the world; w: the table's entries drawn.
    origin: vec4<f32>,
    // The camera's right and up in the world (unit).
    right: vec4<f32>,
    up: vec4<f32>,
    // x: the clock (seconds, wrapped); y: its wrap (seconds); z: the opacity; w: the fewest pixels
    // a sprite is drawn wide.
    clock: vec4<f32>,
    // xy: the wind's direction (Bevy x, z, unit); z: its strength 0..1; w: unused.
    wind: vec4<f32>,
    // xy: the gusts' carried displacement; zw: unused.
    gust: vec4<f32>,
    // x: the projection's y scale; y: the main pass's height (pixels); zw: unused.
    view: vec4<f32>,
    // rgb: the light all about (linear); w: 1 to blend in display values.
    light: vec4<f32>,
    // rgb: the fog colour (linear); w: unused.
    fog_colour: vec4<f32>,
    // The game's fog: near, far, power, strength.
    fog: vec4<f32>,
    // The local wind's table (globals.rs `NvfLocalWind`, as wind_field.wesl takes it).
    local_info: vec4<f32>,
    local: array<vec4<f32>, 16>,
}

// Entry k: vector 2k is its place (xyz, the world; w the side of the square of ground it stands
// for) and 2k + 1 its sprites (x how many, the last one by its fraction; y the kind; z the seed, a
// whole number under 2^24; w unused).
struct Table {
    entries: array<vec4<f32>, 768>,
}

@group(0) @binding(0) var<uniform> spawn: Spawn;
@group(0) @binding(1) var<uniform> table: Table;

// The table's entries and a kind's sprites in one (ground_spawn.rs ENTRY_MOST, PER_KIND); six
// vertices a sprite.
const ENTRIES: u32 = 384u;
const PER_KIND: u32 = 12u;
// The kinds (ground_spawn.rs `Kind`).
const KIND_INSECT: u32 = 0u;
const KIND_LITTER: u32 = 1u;
const KIND_SAND: u32 = 2u;
// A sprite's life by kind (seconds, each varied by three tenths either way), and the shares of
// it over which it fades in and out.
const LIFE_INSECT: f32 = 6.0;
const LIFE_LITTER: f32 = 5.0;
const LIFE_SAND: f32 = 2.5;
const FADE_IN: f32 = 0.15;
const FADE_OUT: f32 = 0.2;
// Sprites are spread over at most this much of the square their place stands for (units): only
// the place's own height is known, so a wide spread would float over a slope.
const SPREAD_MOST: f32 = 256.0;
// None in the player's face: from nothing at the first distance to whole at the second (units).
const NEAR_FROM: f32 = 30.0;
const NEAR_TO: f32 = 90.0;
// Insects: they hover between these heights over the ground (units), wander this far about
// their place and jitter this far; a speck's radius; its opacity; how far the weather's wind
// carries one in a second at full strength; the local air shoves one this many seconds of its
// travel, at most this far, and scatters the swarm between these speeds (units a second).
const INSECT_LOW: f32 = 20.0;
const INSECT_HIGH: f32 = 120.0;
const INSECT_WANDER: f32 = 18.0;
const INSECT_JITTER: f32 = 3.0;
const INSECT_SIZE: f32 = 0.9;
const INSECT_ALPHA: f32 = 0.85;
const INSECT_DRIFT: f32 = 6.0;
const INSECT_AIR_SECS: f32 = 0.08;
const INSECT_AIR_MOST: f32 = 60.0;
const SCATTER_FROM: f32 = 150.0;
const SCATTER_GONE: f32 = 700.0;
// Litter: its speed downwind at full wind (units a second), how high a hop lifts it at most, its
// rest height, its side to side flutter (units), a fleck's half size, its tumble (radians a
// second at full wind) and its opacity; the local air carries it this many seconds of its travel,
// at most this far.
const LITTER_SPEED: f32 = 260.0;
const LITTER_RISE: f32 = 70.0;
const LITTER_LIFT: f32 = 3.0;
const LITTER_FLUTTER: f32 = 10.0;
const LITTER_SIZE: f32 = 2.6;
const LITTER_SPIN: f32 = 9.0;
const LITTER_ALPHA: f32 = 0.9;
const LITTER_AIR_SECS: f32 = 0.25;
const LITTER_AIR_MOST: f32 = 140.0;
// Sand: its speed downwind at full wind (units a second), the band over the ground it skates in
// (from the lift, units), a streak's length at full wind and its width (units), its opacity; the
// local air's carry as the litter's.
const SAND_SPEED: f32 = 420.0;
const SAND_LIFT: f32 = 2.0;
const SAND_BAND: f32 = 10.0;
const SAND_LENGTH: f32 = 70.0;
const SAND_WIDTH: f32 = 5.0;
const SAND_ALPHA: f32 = 0.28;
const SAND_AIR_SECS: f32 = 0.2;
// The tints, times the light all about (linear): a dark speck, a dry leaf, pale sand. The share
// of that light a sprite takes: under the fog colour, so none glows against the ground.
const INSECT_TINT: vec3<f32> = vec3<f32>(0.05, 0.045, 0.04);
const LITTER_TINT: vec3<f32> = vec3<f32>(0.42, 0.33, 0.2);
const SAND_TINT: vec3<f32> = vec3<f32>(0.78, 0.68, 0.52);
const LIGHT_SHARE: f32 = 0.7;
const DISPLAY_GAMMA: f32 = 2.2;
const DISPLAY_OPACITY: f32 = 1.5;
const TAU: f32 = 6.2831853;
const PI: f32 = 3.14159265;

struct SpawnOut {
    @builtin(position) position: vec4<f32>,
    // rgb: the colour times the opacity (premultiplied); a: the opacity.
    @location(0) colour: vec4<f32>,
    // The place on the sprite's quad, -1..1 each way.
    // At the covered samples: under MSAA a pixel's centre can lie outside the quad.
    @location(1) @interpolate(perspective, centroid) at: vec2<f32>,
    // x: the kind.
    @location(2) @interpolate(flat) shape: vec4<f32>,
}

// A PCG hash (rain_impacts.wesl `imp_hash`'s lines).
fn gs_hash(n: u32) -> u32 {
    let state = n * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

// Draw `k` of a seed, 0..1.
fn gs_unit(seed: u32, k: u32) -> f32 {
    return f32(gs_hash(seed + k * 1663821227u) >> 8u) / 16777216.0;
}

// The game's fog share at distance `d` (rain_impacts.wesl `imp_fog_share`).
fn gs_fog_share(d: f32) -> f32 {
    let t = clamp((d - spawn.fog.x) / max(spawn.fog.y - spawn.fog.x, 1.0), 0.0, 1.0);
    let power = select(1.0, spawn.fog.z, spawn.fog.z > 0.0);
    return select(0.0, pow(t, power), t > 0.0) * clamp(spawn.fog.w, 0.0, 1.0);
}

fn gs_to_space(c: vec3<f32>) -> vec3<f32> {
    if spawn.light.w > 0.5 {
        return pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / DISPLAY_GAMMA));
    }
    return max(c, vec3<f32>(0.0));
}

fn gs_from_space(c: vec3<f32>) -> vec3<f32> {
    if spawn.light.w > 0.5 {
        return pow(max(c, vec3<f32>(0.0)), vec3<f32>(DISPLAY_GAMMA));
    }
    return max(c, vec3<f32>(0.0));
}

// A push held under `most` (units): the push itself while small.
fn gs_held(push: vec3<f32>, most: f32) -> vec3<f32> {
    return push / sqrt(1.0 + dot(push, push) / (most * most));
}

@vertex
fn ground_spawn_vertex(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> SpawnOut {
    var out: SpawnOut;
    // A sprite not drawn: every corner at one point outside the clip volume.
    out.position = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    out.colour = vec4<f32>(0.0);
    out.at = vec2<f32>(0.0);
    out.shape = vec4<f32>(0.0);
    let sprite = vertex / 6u;
    let corner = vertex % 6u;
    if instance >= ENTRIES || f32(instance) >= spawn.origin.w || sprite >= PER_KIND {
        return out;
    }
    let place = table.entries[2u * instance];
    let data = table.entries[2u * instance + 1u];
    let count = data.x;
    if f32(sprite) >= count {
        return out;
    }
    // The entry's last sprite comes and goes by its fraction, so a count never pops.
    let last = clamp(count - f32(sprite), 0.0, 1.0);
    let kind = u32(clamp(data.y, 0.0, 2.0) + 0.5);
    let seed = gs_hash(u32(max(data.z, 0.0)) ^ gs_hash(sprite * 7919u + kind * 104729u + 1u));

    // Its life: a whole number of lives fit the clock's wrap, so the wrap moves nothing; each
    // time round takes a new seed, so no path repeats.
    var life = LIFE_INSECT;
    if kind == KIND_LITTER {
        life = LIFE_LITTER;
    } else if kind == KIND_SAND {
        life = LIFE_SAND;
    }
    life *= 0.7 + 0.6 * gs_unit(seed, 0u);
    let wrap = max(spawn.clock.y, 1.0);
    let lives = max(round(wrap / life), 1.0);
    let lived = wrap / lives;
    let t = spawn.clock.x / lived + gs_unit(seed, 1u);
    let round_no = floor(t);
    let age = t - round_no;
    let secs = age * lived;
    let cs = gs_hash(seed ^ gs_hash(u32(round_no) % u32(lives) + 17u));
    var alpha = smoothstep(0.0, FADE_IN, age) * (1.0 - smoothstep(1.0 - FADE_OUT, 1.0, age)) * last * clamp(spawn.clock.z, 0.0, 1.0);

    // Where it starts: somewhere in the middle of the square its place stands for, at the
    // place's own height (offsets about the camera from here on).
    let spread = min(place.w, SPREAD_MOST);
    let home = place.xyz - spawn.origin.xyz + vec3<f32>((gs_unit(cs, 2u) - 0.5) * spread, 0.0, (gs_unit(cs, 3u) - 0.5) * spread);
    let up = vec3<f32>(0.0, 1.0, 0.0);
    let way = vec3<f32>(spawn.wind.x, 0.0, spawn.wind.y);
    let blow = clamp(spawn.wind.z, 0.0, 1.0);
    let gust = nvf_wind_gust(home.xz + spawn.origin.xz, spawn.gust.xy, blow, length(home));
    // The local wind there: one test in a frame without a source.
    var air = vec3<f32>(0.0);
    if spawn.local_info.x > 0.0 {
        air = nvf_local_wind_air(spawn.local_info, spawn.local, home + spawn.origin.xyz + up * 16.0);
    }

    // The sprite's middle and its quad's two half axes (the world's), by kind.
    var centre = home;
    var ax = spawn.right.xyz;
    var ay = spawn.up.xyz;
    var tint = INSECT_TINT;
    if kind == KIND_INSECT {
        // A speck hovering about its place: three slow turns of its own and a quick jitter; the
        // weather's wind hardly moves it, a strong local air shoves it off and thins the swarm.
        let height = INSECT_LOW + (INSECT_HIGH - INSECT_LOW) * gs_unit(cs, 4u);
        let wander = vec3<f32>(sin(secs * 1.9 + TAU * gs_unit(cs, 5u)), 0.6 * sin(secs * 2.7 + TAU * gs_unit(cs, 6u)), cos(secs * 1.3 + TAU * gs_unit(cs, 7u))) * INSECT_WANDER;
        let jitter = vec3<f32>(sin(secs * 9.1 + TAU * gs_unit(cs, 8u)), sin(secs * 11.3 + TAU * gs_unit(cs, 9u)), cos(secs * 7.7 + TAU * gs_unit(cs, 10u))) * INSECT_JITTER;
        centre = home + up * height + wander + jitter + way * (blow * INSECT_DRIFT * secs) + gs_held(air * INSECT_AIR_SECS, INSECT_AIR_MOST);
        let size = INSECT_SIZE * (0.7 + 0.6 * gs_unit(seed, 11u));
        ax = spawn.right.xyz * size;
        ay = spawn.up.xyz * size;
        alpha *= INSECT_ALPHA * (1.0 - smoothstep(SCATTER_FROM, SCATTER_GONE, length(air)));
        tint = INSECT_TINT;
    } else if kind == KIND_LITTER {
        // A fleck lifted off the ground and carried downwind in one to three hops, each lower
        // than the last, fluttering across the wind and tumbling as it goes; the local air
        // carries it too.
        let speed = LITTER_SPEED * blow * (0.5 + gust) * (0.7 + 0.6 * gs_unit(cs, 4u));
        let hops = 1.0 + floor(3.0 * gs_unit(cs, 5u));
        let hop = abs(sin(PI * age * hops)) * (1.0 - 0.6 * age);
        let rise = LITTER_RISE * blow * (0.4 + 0.6 * gust) * (0.5 + gs_unit(cs, 6u)) * hop;
        let across = vec3<f32>(-way.z, 0.0, way.x) * (sin(secs * 3.1 + TAU * gs_unit(cs, 7u)) * LITTER_FLUTTER * hop);
        centre = home + way * (speed * (secs - 0.5 * lived)) + up * (LITTER_LIFT + rise) + across + gs_held(air * LITTER_AIR_SECS, LITTER_AIR_MOST);
        // The tumble: a turn in the picture's plane, and a turn about the fleck's own length
        // that shows it edge on and flat by turns.
        let spin = LITTER_SPIN * (0.3 + blow) * (0.5 + gs_unit(cs, 8u));
        let turn = secs * spin + TAU * gs_unit(cs, 9u);
        let flip = secs * spin * 1.7 + TAU * gs_unit(cs, 10u);
        let size = LITTER_SIZE * (0.6 + 0.8 * gs_unit(seed, 11u));
        let thin = max(abs(cos(flip)), 0.18);
        ax = (spawn.right.xyz * cos(turn) + spawn.up.xyz * sin(turn)) * size;
        ay = (spawn.up.xyz * cos(turn) - spawn.right.xyz * sin(turn)) * (size * 0.55 * thin);
        alpha *= LITTER_ALPHA;
        tint = LITTER_TINT * (0.75 + 0.5 * gs_unit(seed, 12u));
    } else {
        // A streak of sand skating low along the wind, as long as the wind is strong, turned
        // about its length to face the camera; thicker in a gust, carried by the local air.
        let speed = SAND_SPEED * blow * (0.5 + gust) * (0.8 + 0.4 * gs_unit(cs, 4u));
        centre = home + way * (speed * (secs - 0.5 * lived)) + up * (SAND_LIFT + SAND_BAND * gs_unit(cs, 5u)) + gs_held(air * SAND_AIR_SECS, LITTER_AIR_MOST);
        var along = way;
        if dot(along, along) < 0.25 {
            along = spawn.right.xyz;
        }
        var side = cross(along, -centre);
        side = side * inverseSqrt(max(dot(side, side), 1.0e-12));
        let reach = SAND_LENGTH * (0.6 + 0.8 * gs_unit(seed, 11u)) * (0.5 + blow);
        ax = along * (0.5 * reach);
        ay = side * (0.5 * SAND_WIDTH * (0.7 + 0.6 * gs_unit(seed, 12u)));
        alpha *= SAND_ALPHA * (0.35 + 0.65 * gust);
        tint = SAND_TINT;
    }

    // Never thinner than the fewest pixels: widened, and fainter alike.
    let dist = length(centre);
    let pixel = 2.0 * max(dist, 1.0) / (max(spawn.view.x, 1.0e-4) * max(spawn.view.y, 1.0));
    let least = 0.5 * max(spawn.clock.w, 0.0) * pixel;
    let lx = max(length(ax), 1.0e-6);
    let ly = max(length(ay), 1.0e-6);
    let wx = max(lx, least);
    let wy = max(ly, least);
    ax = ax * (wx / lx);
    ay = ay * (wy / ly);
    alpha *= (lx / wx) * (ly / wy) * smoothstep(NEAR_FROM, NEAR_TO, dist);
    let fog = gs_fog_share(dist);
    alpha = clamp(alpha * (1.0 - fog), 0.0, 1.0);
    if alpha <= 1.0e-4 {
        return out;
    }

    // The quad's corner: two triangles, -1..1 each way.
    var xs = array<f32, 6>(-1.0, 1.0, 1.0, -1.0, 1.0, -1.0);
    var ys = array<f32, 6>(-1.0, -1.0, 1.0, -1.0, 1.0, 1.0);
    let x = xs[corner];
    let y = ys[corner];
    out.position = spawn.clip_from_local * vec4<f32>(centre + ax * x + ay * y, 1.0);
    out.at = vec2<f32>(x, y);
    out.shape = vec4<f32>(f32(kind), 0.0, 0.0, 0.0);
    // Unlit: the tint in the light all about, back to the fog colour with distance.
    let own = tint * max(spawn.light.rgb, vec3<f32>(0.0)) * LIGHT_SHARE;
    let c = gs_from_space(mix(gs_to_space(own), gs_to_space(spawn.fog_colour.rgb), fog));
    let over = select(alpha, pow(alpha, DISPLAY_OPACITY), spawn.light.w > 0.5);
    out.colour = vec4<f32>(c * over, over);
    return out;
}

@fragment
fn ground_spawn_fragment(in: SpawnOut) -> @location(0) vec4<f32> {
    // Every share clamped at 0: past a quad's edge under MSAA it would turn negative and draw black.
    let x = in.at.x;
    let y = in.at.y;
    let r2 = x * x + y * y;
    var v = 0.0;
    if in.shape.x < 0.5 {
        // An insect: a soft dot.
        let d = clamp(1.0 - r2, 0.0, 1.0);
        v = d * d;
    } else if in.shape.x < 1.5 {
        // A fleck of litter: the quad's own oval, its edge softened.
        v = clamp((1.0 - r2) * 3.0, 0.0, 1.0);
    } else {
        // A streak of sand: soft across, softer still towards both ends.
        let across = clamp(1.0 - y * y, 0.0, 1.0);
        let along = clamp(1.0 - x * x, 0.0, 1.0);
        v = across * along * along;
    }
    return in.colour * clamp(v, 0.0, 1.0);
}
