// A lightning flash lit inside the cloud it strikes from (cloud_flash.rs; Advanced weather). A
// helper module: no bindings, its callers pass what it reads. An engineering choice of
// NVForever's own for the enhanced look [design].

// cloud_flash.rs CORE_GAIN, RIM_GAIN, DOME_FLOOR, DOME_PEAK, DOME_SPREAD, DOME_ON (a test compares them).
const CLOUD_FLASH_CORE: f32 = 1.6;
const CLOUD_FLASH_RIM: f32 = 0.12;
const CLOUD_FLASH_DOME_FLOOR: f32 = 0.35;
const CLOUD_FLASH_DOME_PEAK: f32 = 2.0;
const CLOUD_FLASH_DOME_SPREAD: f32 = 0.12;
const CLOUD_FLASH_DOME_ON: f32 = 4.0;
// The "Lightning inside clouds" row's shaping (cloud_flash.rs SHAPED, BACK_RIM, BACK_CORE,
// FRONT_GAIN, DEPTH_FADE, INSIDE_SOFT, DOME_SHAPED, DOME_THIN, DOME_THICK; the same test).
const CLOUD_FLASH_SHAPED: f32 = 2.0;
const CLOUD_FLASH_BACK_RIM: f32 = 1.4;
const CLOUD_FLASH_BACK_CORE: f32 = 0.18;
const CLOUD_FLASH_FRONT: f32 = 0.55;
const CLOUD_FLASH_DEPTH: f32 = 0.4;
const CLOUD_FLASH_SOFT: f32 = 0.75;
const CLOUD_FLASH_DOME_SHAPED: f32 = 8.0;
const CLOUD_FLASH_DOME_THIN: f32 = 1.5;
const CLOUD_FLASH_DOME_THICK: f32 = 0.45;

// What a cloud of alpha `a` (0..1) passes on of a light behind it, toward the viewer
// (cloud_flash.rs `silver`, the same arithmetic): none in clear sky, most (1) at a third, none
// through a cloud that lets nothing through; the bright rim about a backlit cloud [design].
fn nvf_cloud_flash_silver(a: f32) -> f32 {
    return 6.75 * a * (1.0 - a) * (1.0 - a);
}

// The row's glow for a cloud of alpha `a` (0..1, above 0) met `d` along the view ray `dir`,
// the flash at `at.xyz` from the camera, `at.w` the inverse of its radius (cloud_flash.rs
// `shaped_gain`, the same arithmetic): the factor on the flash's light. Three cases by where
// the cloud lies along the ray against the ray's nearest point to the flash, blended by a lobe
// `mu` (1 the flash straight behind the cloud, -1 straight before it, 0 at it):
// - behind the flash's light path (`mu` toward 1): backlit, the light passed through the cloud
//   (nvf_cloud_flash_silver: bright rims) and a little through a thick core;
// - about the flash (`mu` near 0): the interior glow, as wide as the flash's radius;
// - beyond the flash (`mu` toward -1): the lit face, by the cloud's alpha, weaker (back-scatter).
// All three fall off exponentially with the ray's miss distance and, less, with the depth between
// the cloud and the flash: a distance falloff standing in for the shadowing, with no march
// [design; after Bauer, "Creating the Atmospheric World of Red Dead Redemption 2", SIGGRAPH 2019,
// slides 38-41 as our notes index them (lightning as a few lights with a falloff and a simplified
// exponential extinction; details unverified): inspiration only, no code or numbers taken].
// Never above CLOUD_FLASH_CORE + CLOUD_FLASH_RIM, the peak the glow had before the row.
fn nvf_cloud_flash_shaped(a: f32, dir: vec3<f32>, d: f32, at: vec4<f32>) -> f32 {
    let along = max(dot(at.xyz, dir), 0.0);
    let n = length(dir * along - at.xyz) * at.w;
    let s = (along - d) * at.w;
    let mu = s / sqrt(n * n + s * s + CLOUD_FLASH_SOFT * CLOUD_FLASH_SOFT);
    let back = max(mu, 0.0) * max(mu, 0.0);
    let front = max(-mu, 0.0) * max(-mu, 0.0);
    let inside = 1.0 - back - front;
    let fall = exp(-(n + CLOUD_FLASH_DEPTH * abs(s)));
    let body = a * (0.4 + 0.6 * a);
    let lit = back * (CLOUD_FLASH_BACK_RIM * nvf_cloud_flash_silver(a) + CLOUD_FLASH_BACK_CORE * a)
        + inside * CLOUD_FLASH_CORE * body
        + front * CLOUD_FLASH_FRONT * a;
    return lit * fall + CLOUD_FLASH_RIM * body;
}

// The glow a flash adds to a pixel of the far image (cloud_flash.rs `glow`, the same
// arithmetic): `light` the published premultiplied light with its transmittance in a, `dir` the
// view ray (unit), `dist` the cloud's distance along it (the far image's transmittance-weighted
// distance; 0 or less: unknown), `flash` the flash's light (w 1 while on, CLOUD_FLASH_SHAPED
// with the row), `at` the place from the camera (w the inverse of its radius). Without the row:
// brightest where the ray passes nearest the place, weighted by the cloud the ray met. With it:
// nvf_cloud_flash_shaped (a cloud of unknown distance counts as at the flash's, which is the
// value without the row). None in clear sky. Added after the history is written, so it leaves
// no trace there [design; after Weick and Zhou, "Simulating Tropical Weather in Far Cry 6", GDC
// 2022, slide 122: the flash lit in the upsample; no code or numbers taken].
fn nvf_cloud_flash_glow(light: vec4<f32>, dir: vec3<f32>, dist: f32, flash: vec4<f32>, at: vec4<f32>) -> vec3<f32> {
    let a = clamp(1.0 - light.a, 0.0, 1.0);
    if flash.w < 0.5 || a <= 0.0 {
        return vec3<f32>(0.0);
    }
    let along = max(dot(at.xyz, dir), 0.0);
    if flash.w > CLOUD_FLASH_SHAPED - 0.5 {
        var d = along;
        if dist > 0.0 {
            d = dist;
        }
        return flash.rgb * nvf_cloud_flash_shaped(a, dir, d, at);
    }
    let near = length(dir * along - at.xyz);
    let body = a * (0.4 + 0.6 * a);
    return flash.rgb * body * (CLOUD_FLASH_CORE * exp(-near * at.w) + CLOUD_FLASH_RIM);
}

// The dome layers' lobe for a view direction `dir` (unit), from the sky's `preset.zw`
// (cloud_flash.rs `dome_code`: the place's direction x, and z plus CLOUD_FLASH_DOME_ON, or plus
// CLOUD_FLASH_DOME_SHAPED with the row; 0 off): the flat flash glow times this, between
// CLOUD_FLASH_DOME_FLOOR and CLOUD_FLASH_DOME_PEAK, and 1 while off (cloud_flash.rs `dome_gain`,
// the same arithmetic). With the row the lobe's share is also shaped by the layer's `alpha`
// (the blend weighs the glow by it once already): CLOUD_FLASH_DOME_THIN times where the layer
// is thin (its edges pass the light on), down to CLOUD_FLASH_DOME_THICK where it is opaque (a
// thick part hides the flash behind it); the floor away from the place stays as it was
// (cloud_flash.rs `dome_gain_shaped`). Without the row `alpha` is not read.
fn nvf_cloud_flash_dome(dir: vec3<f32>, code: vec2<f32>, alpha: f32) -> f32 {
    if code.y < CLOUD_FLASH_DOME_ON - 1.5 {
        return 1.0;
    }
    let shaped = code.y > 0.5 * (CLOUD_FLASH_DOME_ON + CLOUD_FLASH_DOME_SHAPED);
    let x = code.x;
    let z = code.y - select(CLOUD_FLASH_DOME_ON, CLOUD_FLASH_DOME_SHAPED, shaped);
    let to = vec3<f32>(x, sqrt(max(1.0 - x * x - z * z, 0.0)), z);
    let c = clamp(dot(dir, to), -1.0, 1.0);
    let lobe = (CLOUD_FLASH_DOME_PEAK - CLOUD_FLASH_DOME_FLOOR) * exp((c - 1.0) / CLOUD_FLASH_DOME_SPREAD);
    if shaped {
        let thin = 1.0 - clamp(alpha, 0.0, 1.0);
        return CLOUD_FLASH_DOME_FLOOR + lobe * (CLOUD_FLASH_DOME_THICK + (CLOUD_FLASH_DOME_THIN - CLOUD_FLASH_DOME_THICK) * thin * thin);
    }
    return CLOUD_FLASH_DOME_FLOOR + lobe;
}
