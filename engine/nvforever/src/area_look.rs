//! The look of an area, translated from the NVR preset Cartographer picks for it
//! (docs/spec-notes/nvr-compat.md, which says what NVR does and where that was read;
//! docs/spec-notes/area-looks.md §7, how the files are read).
//!
//! [`presets`] works out which preset files are stacked for where the camera is and hands
//! their settings here. NVR's own shaders are Direct3D 9 programs and are not run or copied;
//! what is carried over is what its settings mean, as the spec note describes them:
//!
//! - **Tone**: NVR's tonemapping mode 10 (a shoulder on the luminance) with its exposure and
//!   the powers before and after it, on the engine's display-value picture;
//! - **Image Adjust**: saturation, a split tone (dark and light colours) in linear light, a
//!   brightness, mixed in by a strength, and a contrast about the middle;
//! - **Scene**: how bright the sky is beside the ground (SkyMultiplier), and the balance of
//!   ambient to direct light (PBR's AmbientScale and LightingScale beside the default
//!   preset's);
//! - **Weather share**: how much of the game's own image-space grade is let through
//!   (Tonemapping's `Saturation`, `ToneMappingColor`, `WeatherContrast`).
//!
//! The tone and Image Adjust steps are NVR's formulas as the note gives them. What is under
//! them is this engine's lit scene, not NVR's, so one gain on the picture before the tone
//! step ([`SCENE_GAIN`]) is fitted to reference pictures of the modded original
//! [calibrated: nvr-compat.md §6]. The original settings are kept in [`Profile`] as they
//! stand, so the fit can be redone.
//!
//! Drawn by the image-space pass (`imagespace.wesl`) before the game's own grade and never
//! on the Pip-Boy's screen; the lights go through `SkyState::set_area_lights`.

mod presets;

use bevy::prelude::*;
use presets::Settings;

/// NVR's three sets of values: day, night, interiors [documented: nvr-compat.md §1.4].
const CONTEXTS: [&str; 3] = ["Main", "Night", "Interiors"];
#[cfg(test)]
const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];
/// The one tonemapping mode translated so far [documented: nvr-compat.md §1.2].
const MODE_SHOULDER: f32 = 10.0;
/// What the picture is multiplied by before the tone step: this engine's lit scene is darker
/// than the one NVR's PBR shaders hand its tone pass [calibrated: Goodsprings by day and
/// night and the Prospector Saloon, original against engine, nvr-compat.md §6: 1.2 by day, 1.3
/// by night and indoors]. `NVF_AREA_SCENE` overrides it (one number, or day,night,interiors).
const SCENE_GAIN: [f32; 3] = [1.2, 1.3, 1.3];
/// The ambient and direct light move from the default preset's by the square root of the
/// ratio, held to this range [engineering choice: NVR's scales multiply its own light
/// model's result, so between two light models a ratio is a direction more than an amount].
const LIGHT_RANGE: (f32, f32) = (0.75, 1.25);
/// SkyMultiplier is held to this range before it is used.
const SKY_RANGE: (f32, f32) = (0.05, 4.0);
/// Seconds the look takes to follow a change of place or of the hour [engineering choice].
const EASE_SECS: f32 = 0.8;
/// The most `NVF_AREA_LOOK` scales the look by.
const STRENGTH_MAX: f32 = 2.0;
const FIELDS: usize = 24;

/// One context's look: NVR's settings as they stand, and the scene factors made from them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Profile {
    /// 1 when the tone step is drawn (Tonemapping on and mode 10), else 0.
    pub tone: f32,
    pub exposure: f32,
    pub linearization: f32,
    pub gamma: f32,
    /// TonemapContrast, TonemapWhitePoint, TonemapBrightness, TonemapShoulder.
    pub tone_contrast: f32,
    pub white_point: f32,
    pub tone_brightness: f32,
    pub shoulder: f32,
    /// Image Adjust: Strength (0 when it is off), Brightness, Contrast, Saturation, colours.
    pub strength: f32,
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub dark: [f32; 3],
    pub light: [f32; 3],
    /// The share of the game's own grade let through: Tonemapping's Saturation (on its
    /// saturation and brightness), ToneMappingColor (on its tint), WeatherContrast.
    pub weather: f32,
    pub weather_tint: f32,
    pub weather_contrast: f32,
    /// The gain before the tone step, and the factors on the sky, ambient and direct light.
    pub scene: f32,
    pub sky: f32,
    pub ambient: f32,
    pub direct: f32,
}

impl Profile {
    /// No look: nothing is drawn and no light is moved.
    pub const NEUTRAL: Profile = Profile {
        tone: 0.0,
        exposure: 1.0,
        linearization: 1.0,
        gamma: 1.0,
        tone_contrast: 1.0,
        white_point: 1.0,
        tone_brightness: 1.0,
        shoulder: 1.0,
        strength: 0.0,
        brightness: 1.0,
        contrast: 1.0,
        saturation: 1.0,
        dark: [1.0; 3],
        light: [1.0; 3],
        weather: 1.0,
        weather_tint: 1.0,
        weather_contrast: 1.0,
        scene: 1.0,
        sky: 1.0,
        ambient: 1.0,
        direct: 1.0,
    };

    fn array(&self) -> [f32; FIELDS] {
        let (d, l) = (self.dark, self.light);
        [
            self.tone,
            self.exposure,
            self.linearization,
            self.gamma,
            self.tone_contrast,
            self.white_point,
            self.tone_brightness,
            self.shoulder,
            self.strength,
            self.brightness,
            self.contrast,
            self.saturation,
            d[0],
            d[1],
            d[2],
            l[0],
            l[1],
            l[2],
            self.weather,
            self.weather_tint,
            self.weather_contrast,
            self.scene,
            self.sky,
            self.ambient,
        ]
    }

    fn from_array(a: [f32; FIELDS], direct: f32) -> Profile {
        Profile {
            tone: a[0],
            exposure: a[1],
            linearization: a[2],
            gamma: a[3],
            tone_contrast: a[4],
            white_point: a[5],
            tone_brightness: a[6],
            shoulder: a[7],
            strength: a[8],
            brightness: a[9],
            contrast: a[10],
            saturation: a[11],
            dark: [a[12], a[13], a[14]],
            light: [a[15], a[16], a[17]],
            weather: a[18],
            weather_tint: a[19],
            weather_contrast: a[20],
            scene: a[21],
            sky: a[22],
            ambient: a[23],
            direct,
        }
    }

    /// From this look towards `to` by `t` (0 this, 1 `to`): each setting on its own, as NVR
    /// blends its day and night values [documented: nvr-compat.md §1.4].
    pub fn mix(&self, to: &Profile, t: f32) -> Profile {
        // The ends are exact, so a look arrived at compares equal.
        if t <= 0.0 {
            return *self;
        }
        if t >= 1.0 {
            return *to;
        }
        let (a, b) = (self.array(), to.array());
        Profile::from_array(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t), self.direct + (to.direct - self.direct) * t)
    }

    fn near(&self, other: &Profile) -> bool {
        self.array().iter().zip(other.array()).all(|(a, b)| (a - b).abs() < 5e-4) && (self.direct - other.direct).abs() < 5e-4
    }

    /// Whether anything of it is drawn on the picture.
    pub fn drawn(&self) -> bool {
        self.tone > 0.5 || self.strength.abs() > 1e-4 || (self.saturation - 1.0).abs() > 1e-4
    }

    /// What one context of a preset stack `text` says, beside the default preset's stack
    /// `reference` (for the light balance) [documented: nvr-compat.md §1 and §4].
    fn parse(text: &Settings, reference: &Settings, context: usize, scene: f32) -> Profile {
        let name = CONTEXTS[context];
        let get_in = |text: &Settings, shader: &str, part: &str, key: &str| text.get(&format!("Shaders.{shader}.{part}"), key).filter(|v| v.is_finite());
        let get = |shader: &str, key: &str| get_in(text, shader, name, key);
        let mut p = Profile::NEUTRAL;
        if on(text, "Tonemapping") {
            // The mode is not blended: Main's outdoors, Interiors' indoors.
            let mode = get_in(text, "Tonemapping", if context == 2 { "Interiors" } else { "Main" }, "TonemappingMode");
            let values = [
                get("Tonemapping", "Exposure"),
                get("Tonemapping", "Linearization"),
                get("Tonemapping", "Gamma"),
                get("Tonemapping", "TonemapContrast"),
                get("Tonemapping", "TonemapWhitePoint"),
                get("Tonemapping", "TonemapBrightness"),
                get("Tonemapping", "TonemapShoulder"),
            ];
            if let (Some(mode), [Some(e), Some(lin), Some(gamma), Some(k), Some(white), Some(bright), Some(shoulder)]) = (mode, values) {
                if (mode - MODE_SHOULDER).abs() < 0.5 && lin > 0.0 && gamma > 0.0 && bright > 0.0 {
                    p.tone = 1.0;
                    p.exposure = e.max(0.0);
                    p.linearization = lin;
                    p.gamma = gamma;
                    p.tone_contrast = k.max(0.0);
                    p.white_point = white.max(0.0);
                    p.tone_brightness = bright;
                    p.shoulder = shoulder.max(0.0);
                    p.scene = scene;
                    // Beside the default preset's: the engine's picture under the default
                    // preset already has the saturation the original shows with it
                    // [calibrated: nvr-compat.md §6], so only a preset's difference counts.
                    let default = get_in(reference, "Tonemapping", name, "Saturation").filter(|v| *v > 0.01);
                    p.weather = get("Tonemapping", "Saturation").zip(default).map_or(1.0, |(v, d)| (v / d).clamp(0.0, 3.0));
                    p.weather_tint = get("Tonemapping", "ToneMappingColor").map_or(1.0, |v| v.clamp(0.0, 3.0));
                    p.weather_contrast = get("Tonemapping", "WeatherContrast").map_or(1.0, |v| v.clamp(0.0, 3.0));
                    // The sky is multiplied in linear light, the picture here is display
                    // values; indoors NVR leaves the sky alone.
                    if context != 2 {
                        p.sky = get("Tonemapping", "SkyMultiplier").filter(|v| *v > 0.0).map_or(1.0, |v| v.clamp(SKY_RANGE.0, SKY_RANGE.1).powf(1.0 / 2.2));
                    }
                }
            }
        }
        if on(text, "ImageAdjust") {
            if let (Some(s), Some(b)) = (get("ImageAdjust", "Strength"), get("ImageAdjust", "Brightness")) {
                let colour = |which: &str| ["R", "G", "B"].map(|ch| get("ImageAdjust", &format!("{which}Color{ch}")).unwrap_or(1.0));
                p.strength = s.clamp(0.0, 2.0);
                p.brightness = b.max(0.0);
                p.contrast = get("ImageAdjust", "Contrast").unwrap_or(1.0);
                p.saturation = get("ImageAdjust", "Saturation").unwrap_or(1.0).clamp(0.0, 3.0);
                p.dark = colour("Dark");
                p.light = colour("Light");
            }
        }
        if on(text, "PBR") && on(reference, "PBR") {
            let rel = |key: &str| {
                let of = |text: &Settings| get_in(text, "PBR", name, key).map(|v| v.max(0.01));
                of(text).zip(of(reference)).map_or(1.0, |(a, b)| (a / b).sqrt().clamp(LIGHT_RANGE.0, LIGHT_RANGE.1))
            };
            p.ambient = rel("AmbientScale");
            p.direct = rel("LightingScale");
        }
        p
    }

    /// The image-space grade's five values (`imagespace.rs` `ImageSpaceGrade::look_*`) at a
    /// `strength` of the look.
    pub fn uniforms(&self, strength: f32) -> [Vec4; 5] {
        let most = (self.white_point / self.tone_brightness.max(1e-3)).max(1e-3);
        let colour = |c: [f32; 3]| c.map(|v| v.abs().powf(2.2).copysign(v));
        let (d, l) = (colour(self.dark), colour(self.light));
        let drawn = if self.drawn() && strength > 0.0 { 1.0 } else { 0.0 };
        [
            Vec4::new(self.scene, self.linearization, self.exposure, 1.0 / self.gamma.max(1e-3)),
            Vec4::new(self.tone_contrast, most, self.shoulder * 0.01 * most, if self.tone > 0.5 { 1.0 } else { 0.0 }),
            Vec4::new(d[0], d[1], d[2], self.saturation),
            Vec4::new(l[0], l[1], l[2], self.strength),
            Vec4::new(self.brightness, self.contrast, strength, drawn),
        ]
    }

    /// One display value through the tone step and Image Adjust, as the shader draws them
    /// (for the tests and for checking a fit by hand).
    #[cfg(test)]
    fn shade(&self, c: [f32; 3]) -> [f32; 3] {
        let luma = |c: [f32; 3]| c[0] * LUMA[0] + c[1] * LUMA[1] + c[2] * LUMA[2];
        let u = self.uniforms(1.0);
        let mut c = c;
        if u[1].w > 0.5 {
            let mut x = c.map(|v| (v * u[0].x).max(0.0).powf(u[0].y) * u[0].z);
            let (l, most, start) = (luma(x), u[1].y, u[1].z);
            if l > start {
                let span = (most - start).max(1e-4);
                let to = start + span * (1.0 - (-u[1].x * (l - start) / span).exp());
                x = x.map(|v| v * to / l);
            }
            c = x.map(|v| v.max(0.0).powf(u[0].w));
        }
        let grey = luma(c);
        let mut a = c.map(|v| (grey + (v - grey) * u[2].w).max(0.0).powf(2.2));
        for i in 0..3 {
            let t = a[i].clamp(0.0, 1.0);
            let up = t * t * (3.0 - 2.0 * t);
            let new = ((1.0 - up) * a[i] * u[2].to_array()[i] + up * a[i] * u[3].to_array()[i]) * u[4].x;
            a[i] += (new - a[i]) * u[3].w;
            let v = a[i].max(0.0).powf(1.0 / 2.2);
            a[i] = (v + ((v - 0.5) * u[4].y + 0.5 - v) * u[3].w).max(0.0);
        }
        a
    }
}

fn on(text: &Settings, shader: &str) -> bool {
    text.get(&format!("Shaders.{shader}.Status"), "Enabled").is_some_and(|v| v > 0.5)
}

/// An area's look by day, by night and indoors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mood {
    pub profiles: [Profile; 3],
}

impl Mood {
    /// The look of a place's preset stack `text` ([`presets::stacks_for`]), beside
    /// `reference`, NVR's own settings under the default preset alone.
    pub fn parse(text: &Settings, reference: &Settings) -> Mood {
        Mood::parse_with(text, reference, scene_gains(std::env::var("NVF_AREA_SCENE").ok().as_deref()))
    }

    fn parse_with(text: &Settings, reference: &Settings, scene: [f32; 3]) -> Mood {
        Mood { profiles: std::array::from_fn(|i| Profile::parse(text, reference, i, scene[i])) }
    }

    /// The look now: `day` 0 night to 1 day outdoors, the interiors' own indoors.
    pub fn at(&self, day: f32, interior: bool) -> Profile {
        if interior {
            return self.profiles[2];
        }
        self.profiles[1].mix(&self.profiles[0], day.clamp(0.0, 1.0))
    }

    pub fn describe(&self) -> String {
        let one = |name: &str, p: &Profile| {
            let tone = if p.tone > 0.5 {
                format!("tone exposure {:.2} powers {:.2}/{:.2} contrast {:.3} white {:.2} brightness {:.2} gain {:.2}", p.exposure, p.linearization, p.gamma, p.tone_contrast, p.white_point, p.tone_brightness, p.scene)
            } else {
                "tone off".to_string()
            };
            format!(
                "{name}: {tone}; adjust strength {:.2} brightness {:.1} contrast {:.2} saturation {:.2} dark ({:.2}, {:.2}, {:.2}) light ({:.2}, {:.2}, {:.2}); weather share {:.2}/{:.2}/{:.2}; sky x{:.2} ambient x{:.2} direct x{:.2}",
                p.strength, p.brightness, p.contrast, p.saturation, p.dark[0], p.dark[1], p.dark[2], p.light[0], p.light[1], p.light[2], p.weather, p.weather_tint, p.weather_contrast, p.sky, p.ambient, p.direct
            )
        };
        format!("{}; {}; {}", one("day", &self.profiles[0]), one("night", &self.profiles[1]), one("interiors", &self.profiles[2]))
    }
}

/// What `NVF_AREA_SCENE` says: the gain before the tone step, one number for all three
/// contexts or `day,night,interiors`.
fn scene_gains(var: Option<&str>) -> [f32; 3] {
    let given: Vec<f32> = var.unwrap_or("").split(',').filter_map(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite() && *v > 0.0).collect();
    match given.as_slice() {
        [all] => [*all; 3],
        [d, n, i] => [*d, *n, *i],
        _ => SCENE_GAIN,
    }
}

/// How much of the day's values NVR shows at `hour`: 0 by night, 1 by day, rising over the
/// stretch that starts an hour before the climate's sunrise begins and ends an hour before
/// it ends, and falling the same way an hour after its sunset [documented: nvr-compat.md
/// §1.4; hypothesis: a straight ramp, then smoothed, the ramp's own shape was not read].
pub fn day_share(hour: f32, sunrise: (f32, f32), sunset: (f32, f32)) -> f32 {
    let ramp = |from: f32, to: f32| {
        if (to - from).abs() < 1e-4 {
            return if (hour >= to) == (to >= from) { 1.0 } else { 0.0 };
        }
        ((hour - from) / (to - from)).clamp(0.0, 1.0)
    };
    let t = ramp(sunrise.0 - 1.0, sunrise.1 - 1.0) * ramp(sunset.1 + 1.0, sunset.0 + 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The look of where the camera is (`target`, set by `presets::follow_place`) and what of
/// it is on the screen this frame (`shown`, eased towards it).
#[derive(Resource, Clone, Copy, Debug)]
pub struct AreaLook {
    pub target: Option<Mood>,
    pub shown: Profile,
    /// `NVF_AREA_LOOK`: 0 or `off` none of the look, 1 as translated (the default), to 2.
    pub strength: f32,
    started: bool,
}

/// What `NVF_AREA_LOOK` says: the look's strength.
fn strength_of(var: Option<&str>) -> f32 {
    match var.map(str::trim) {
        None | Some("") => 1.0,
        Some(v) if v.eq_ignore_ascii_case("off") => 0.0,
        Some(v) => v.parse::<f32>().ok().filter(|v| v.is_finite()).map_or(1.0, |v| v.clamp(0.0, STRENGTH_MAX)),
    }
}

impl Default for AreaLook {
    fn default() -> Self {
        AreaLook { target: None, shown: Profile::NEUTRAL, strength: strength_of(std::env::var("NVF_AREA_LOOK").ok().as_deref()), started: false }
    }
}

impl AreaLook {
    /// The image-space grade's five values (`imagespace.rs` `ImageSpaceGrade::look_*`).
    pub fn uniforms(&self) -> [Vec4; 5] {
        self.shown.uniforms(self.strength)
    }

    /// What the game's own grade is multiplied towards (`imagespace.rs`): its saturation
    /// times the first; its brightness and its contrast keep the second and the third share
    /// of their distance from 1; its tint amount times the fourth [documented:
    /// nvr-compat.md §1.1]. `None` when the look has no tone step: the grade stays whole.
    pub fn weather_share(&self) -> Option<[f32; 4]> {
        let (p, s) = (&self.shown, self.strength.min(1.0));
        (p.tone > 0.5 && s > 0.0).then(|| {
            let at = |v: f32| 1.0 + (v - 1.0) * s;
            [at(p.weather), at(p.weather), at(p.weather * p.weather_contrast), at(p.weather_tint)]
        })
    }

    /// `dt` seconds on: `shown` towards the look wanted now.
    fn step(&mut self, want: Profile, dt: f32) {
        if !self.started {
            // The first picture has the look whole: no fade in from the engine's own.
            self.started = true;
            self.shown = want;
            return;
        }
        let k = 1.0 - (-dt.max(0.0) / EASE_SECS).exp();
        let next = self.shown.mix(&want, k);
        self.shown = if next.near(&want) { want } else { next };
    }
}

pub struct AreaLookPlugin;

impl Plugin for AreaLookPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AreaLook>();
        app.add_systems(Update, ease.before(crate::sky::update_sky));
        // Where the preset reading ran before (PostUpdate, once the frame's place is
        // settled); the new target is eased in from the next frame's Update.
        app.add_systems(PostUpdate, (presets::load, presets::follow_place).chain());
    }
}

/// Ease the look towards the area's for the hour, and give the lights their share.
fn ease(time: Res<Time>, mut look: ResMut<AreaLook>, sky: Option<ResMut<crate::sky::SkyState>>) {
    let Some(mut sky) = sky else { return };
    let (day, interior) = (day_share(sky.hour.rem_euclid(24.0), sky.climate.sunrise, sky.climate.sunset), sky.interior.is_some());
    let want = look.target.map_or(Profile::NEUTRAL, |m| m.at(day, interior));
    if !look.started || look.shown != want {
        look.step(want, time.delta_secs());
    }
    let s = look.strength.min(1.0);
    let lights = [look.shown.ambient, look.shown.direct, look.shown.sky].map(|v| 1.0 + (v - 1.0) * s);
    // Written only when it moved: the sky's lights are worked out again on a change.
    if sky.area_lights().iter().zip(lights).any(|(a, b)| (a - b).abs() > 2e-3) {
        sky.set_area_lights(lights);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The values of Hikikomori Legacy NVR's presets [observed: `NVRPresets\Default.ini`,
    // `DCWorld.ini`, `Freeside.ini`].
    const DEFAULT: &str = "[Shaders.Tonemapping.Status]\nEnabled=true\n[Shaders.ImageAdjust.Status]\nEnabled=true\n[Shaders.PBR.Status]\nEnabled=true\n\
[Shaders.Tonemapping.Main]\nExposure=3.0\nGamma=1.3\nLinearization=1.15\nSaturation=1.5\nSkyMultiplier=0.35\nToneMappingColor=1.0\nTonemapBrightness=1.0\nTonemapContrast=0.325\nTonemapShoulder=1.1\nTonemapWhitePoint=0.95\nTonemappingMode=10\nWeatherContrast=0.0\n\
[Shaders.Tonemapping.Night]\nExposure=2.75\nGamma=1.1\nLinearization=1.0\nSaturation=0.9\nSkyMultiplier=0.4\nToneMappingColor=1.0\nTonemapBrightness=1.0\nTonemapContrast=0.3625\nTonemapShoulder=1.0\nTonemapWhitePoint=1.0\nWeatherContrast=0.1\n\
[Shaders.Tonemapping.Interiors]\nExposure=2.75\nGamma=1.65\nLinearization=1.55\nSaturation=0.65\nSkyMultiplier=0.75\nToneMappingColor=1.0\nTonemapBrightness=1.7\nTonemapContrast=0.8\nTonemapShoulder=1.0\nTonemapWhitePoint=1.0\nTonemappingMode=10\nWeatherContrast=0.1\n\
[Shaders.ImageAdjust.Main]\nStrength=0.1\nBrightness=13.5\nContrast=3.25\nSaturation=1.0\nDarkColorR=0.2\nDarkColorG=0.275\nDarkColorB=-0.275\nLightColorR=0.3\nLightColorG=0.45\nLightColorB=0.6\n\
[Shaders.ImageAdjust.Night]\nStrength=0.1\nBrightness=10.0\nContrast=1.0\nSaturation=1.0\nDarkColorR=0.35\nDarkColorG=0.35\nDarkColorB=0.45\nLightColorR=0.35\nLightColorG=0.35\nLightColorB=0.45\n\
[Shaders.ImageAdjust.Interiors]\nStrength=0.1\nBrightness=1.0\nContrast=0.95\nSaturation=1.15\nDarkColorR=0.25\nDarkColorG=0.25\nDarkColorB=0.2\nLightColorR=0.45\nLightColorG=-0.25\nLightColorB=0.2\n\
[Shaders.PBR.Main]\nAmbientScale=1.75\nLightingScale=0.75\n[Shaders.PBR.Interiors]\nAmbientScale=2.0\nLightingScale=0.8\n";

    const CAPITAL: &str = "[Shaders.Tonemapping.Main]\nExposure=2.6\nGamma=1.1\nLinearization=1.05\nSaturation=0.75\nSkyMultiplier=1.0\nTonemapContrast=0.55\nTonemapShoulder=1.2\nTonemapWhitePoint=1.15\nTonemappingMode=10\n\
[Shaders.ImageAdjust.Main]\nStrength=0.125\nBrightness=16.0\nContrast=2.0\nSaturation=0.75\nDarkColorR=0.7\nDarkColorG=0.675\nDarkColorB=0.25\nLightColorR=0.42\nLightColorG=0.5\nLightColorB=0.1\n\
[Shaders.PBR.Main]\nAmbientScale=0.8\nLightingScale=0.25\n";

    fn luma(c: [f32; 3]) -> f32 {
        c[0] * LUMA[0] + c[1] * LUMA[1] + c[2] * LUMA[2]
    }

    /// `over` stacked on the default preset, as `presets::stacks_for` does (the key rule
    /// left out: these presets name only what the default does).
    fn stack(over: &str) -> Settings {
        Settings::parse(&format!("{over}\n{DEFAULT}"))
    }

    fn mood(over: &str) -> Mood {
        Mood::parse_with(&stack(over), &Settings::parse(DEFAULT), [1.0; 3])
    }

    #[test]
    fn the_default_days_tone_step_is_the_shoulder_the_note_gives() {
        // nvr-compat.md §1.2's table (gain 1, Image Adjust left out): grey in, grey out.
        let mut day = mood("").profiles[0];
        day.strength = 0.0;
        for (grey, out) in [(0.1, 0.13), (0.2, 0.23), (0.5, 0.46), (0.8, 0.61), (1.0, 0.69)] {
            let got = day.shade([grey; 3])[0];
            assert!((got - out).abs() < 0.012, "{grey} gives {got}, the note says {out}");
        }
        // The shoulder works on the luminance: a colour keeps its ratios through it.
        let c = day.shade([0.8, 0.4, 0.2]);
        assert!((c[0] / c[1] - (0.8f32 / 0.4).powf(1.15 / 1.3)).abs() < 0.02, "{c:?}");
    }

    #[test]
    fn image_adjust_is_a_split_tone_in_linear_light() {
        let day = mood("").profiles[0];
        // Against the same step without Image Adjust: dark tones lose blue (the dark colour's
        // blue is under 0), light tones gain it.
        let mut plain = day;
        plain.strength = 0.0;
        let dark = day.shade([0.15; 3]);
        let (light, light0) = (day.shade([0.95; 3]), plain.shade([0.95; 3]));
        assert!(dark[2] < dark[0] && dark[2] < dark[1], "{dark:?}");
        assert!(light[2] > light[0], "{light:?}");
        assert!(luma(light) > luma(light0), "the light colours lift the top: {light:?} {light0:?}");
    }

    #[test]
    fn a_colour_under_zero_takes_away_and_never_turns_the_picture_magenta() {
        // Most interiors: light colour 0.45, -0.25, 0.2.
        let indoors = mood("").profiles[2];
        for grey in [0.1, 0.3, 0.6, 0.9] {
            let c = indoors.shade([grey; 3]);
            assert!(c.iter().all(|v| v.is_finite() && *v >= 0.0), "{c:?}");
            assert!((c[1] / c[0]) > 0.9 && (c[2] / c[0]) < 1.1, "close to grey, not magenta: {grey} gives {c:?}");
        }
        // Freeside by day: light colour -0.4, -0.475, 0.0001 at 0.1 x 14.5.
        let freeside = mood("[Shaders.ImageAdjust.Main]\nStrength=0.1\nBrightness=14.5\nContrast=2.75\nSaturation=0.95\nDarkColorR=-0.15\nDarkColorG=0.15\nDarkColorB=-0.1\nLightColorR=-0.4\nLightColorG=-0.475\nLightColorB=0.0001\n").profiles[0];
        let c = freeside.shade([0.7; 3]);
        assert!(c[1] / c[0] > 0.85 && c[2] / c[0] < 1.3, "{c:?}");
    }

    #[test]
    fn the_fitted_gain_brings_the_references_close() {
        // The Prospector Saloon's lower half: 0.08 in the engine, 0.19 in the original;
        // Goodsprings' noon ground 0.62 and 0.63 [calibrated: nvr-compat.md §6].
        let m = Mood::parse_with(&Settings::parse(DEFAULT), &Settings::parse(DEFAULT), SCENE_GAIN);
        let indoors = luma(m.profiles[2].shade([0.08; 3]));
        assert!((0.15..0.24).contains(&indoors), "{indoors}");
        let ground = luma(m.profiles[0].shade([0.62; 3]));
        assert!((0.55..0.67).contains(&ground), "{ground}");
    }

    #[test]
    fn the_scene_factors_follow_the_preset() {
        let default = mood("");
        let d = default.profiles[0];
        assert!((d.sky - 0.35f32.powf(1.0 / 2.2)).abs() < 1e-4, "{d:?}");
        assert_eq!((d.ambient, d.direct), (1.0, 1.0), "the default preset keeps the engine's own light balance");
        assert_eq!(default.profiles[2].sky, 1.0, "no sky multiplier indoors");
        assert_eq!((d.weather, d.weather_contrast), (1.0, 0.0));
        let capital = mood(CAPITAL).profiles[0];
        assert_eq!(capital.sky, 1.0);
        assert!(capital.ambient < 0.8 && capital.direct == LIGHT_RANGE.0, "{capital:?}");
        assert_eq!((capital.exposure, capital.saturation, capital.weather), (2.6, 0.75, 0.5));
        // What the Capital Wasteland's file leaves out comes from the default below it.
        assert_eq!(capital.tone_brightness, 1.0);
        assert_eq!(mood(CAPITAL).profiles[1], default.profiles[1]);
    }

    #[test]
    fn another_tonemapping_mode_or_none_draws_no_tone_step() {
        let other = mood("[Shaders.Tonemapping.Main]\nTonemappingMode=6\n");
        assert_eq!(other.profiles[0].tone, 0.0);
        assert_eq!((other.profiles[0].scene, other.profiles[0].sky, other.profiles[0].weather), (1.0, 1.0, 1.0));
        assert!(other.profiles[0].drawn(), "Image Adjust is still drawn");
        let none = Settings::default();
        assert_eq!(Mood::parse_with(&none, &none, SCENE_GAIN).profiles, [Profile::NEUTRAL; 3]);
        let off = Settings::parse(&DEFAULT.replace("Enabled=true", "Enabled=false"));
        assert_eq!(Mood::parse_with(&off, &Settings::parse(DEFAULT), SCENE_GAIN).profiles[0], Profile::NEUTRAL);
        let look = AreaLook { target: None, shown: Profile::NEUTRAL, strength: 1.0, started: true };
        assert_eq!(look.uniforms()[4].w, 0.0, "the shader skips a neutral look");
        assert_eq!(look.weather_share(), None);
    }

    #[test]
    fn the_games_own_grade_keeps_the_share_the_preset_lets_through() {
        let day = AreaLook { target: None, shown: mood("").profiles[0], strength: 1.0, started: true };
        // The default preset: the weather's saturation as it is; WeatherContrast 0, none of its contrast.
        assert_eq!(day.weather_share(), Some([1.0, 1.0, 0.0, 1.0]));
        let half = AreaLook { strength: 0.5, ..day };
        assert_eq!(half.weather_share(), Some([1.0, 1.0, 0.5, 1.0]));
    }

    #[test]
    fn day_and_night_follow_the_clock_and_the_climates_times() {
        // Sunrise 5:00 to 8:00, sunset 17:00 to 20:00.
        let (rise, set) = ((5.0, 8.0), (17.0, 20.0));
        assert_eq!(day_share(3.9, rise, set), 0.0);
        assert_eq!(day_share(7.0, rise, set), 1.0);
        assert_eq!(day_share(12.0, rise, set), 1.0);
        assert_eq!(day_share(18.0, rise, set), 1.0, "day until an hour after the sunset begins");
        assert!((day_share(19.5, rise, set) - 0.5).abs() < 1e-5);
        assert_eq!(day_share(21.0, rise, set), 0.0);
        assert_eq!(day_share(0.5, rise, set), 0.0);
    }

    #[test]
    fn the_look_blends_and_eases_in() {
        let m = mood(CAPITAL);
        assert_eq!(m.at(1.0, false), m.profiles[0]);
        assert_eq!(m.at(0.0, false), m.profiles[1]);
        assert_eq!(m.at(1.0, true), m.profiles[2]);
        let half = m.at(0.5, false);
        assert!((half.exposure - 0.5 * (m.profiles[0].exposure + m.profiles[1].exposure)).abs() < 1e-6);
        let mut look = AreaLook { target: Some(m), shown: Profile::NEUTRAL, strength: 1.0, started: false };
        look.step(Profile::NEUTRAL, 0.016);
        look.step(m.profiles[0], 0.016);
        assert!(look.shown.exposure > 1.0 && look.shown.exposure < m.profiles[0].exposure, "part of the way after one frame");
        for _ in 0..900 {
            look.step(m.profiles[0], 0.016);
        }
        assert_eq!(look.shown, m.profiles[0]);
    }

    #[test]
    fn the_strength_and_the_scene_gain_come_from_the_environment() {
        assert_eq!(strength_of(None), 1.0);
        assert_eq!(strength_of(Some("off")), 0.0);
        assert_eq!(strength_of(Some("0.5")), 0.5);
        assert_eq!(strength_of(Some("9")), STRENGTH_MAX);
        assert_eq!(strength_of(Some("words")), 1.0);
        assert_eq!(scene_gains(None), SCENE_GAIN);
        assert_eq!(scene_gains(Some("1.5")), [1.5; 3]);
        assert_eq!(scene_gains(Some("1.2, 1.1, 1.6")), [1.2, 1.1, 1.6]);
        assert_eq!(scene_gains(Some("nonsense")), SCENE_GAIN);
    }
}
