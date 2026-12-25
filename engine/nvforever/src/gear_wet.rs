//! The gear in hand wet by the rain (`graphics.rs` switch `advanced-weather`;
//! docs/design/weather-wind.md): the weapon held in first person and the Pip-Boy on the arm take a
//! water film, drops on what faces up and, once the drops pass about 0.4, beads running down their
//! steep sides under the world's gravity with thin trails behind them, and dry again; the
//! arms' skin and sleeves take a light film. An engineering choice of NVForever's own, not a fact
//! about the original game [design; the split into a component that keeps each moving thing's
//! wetness on its own clock and a shader that draws detail by orientation follows Weick and Zhou,
//! "Simulating Tropical Weather in Far Cry 6", GDC 2022, slides 44 and 48-50; no code or numbers
//! taken].
//!
//! - **How wet** ([`Store`]): a film and the drops, each following `dW/dt = a (1 − W) − b W` stepped
//!   exactly ([`crate::rain_wet::relax`]), so frame rate does not change it. The rain that wets is
//!   what reaches the player ([`reaching`]): [`crate::rain_haze::RainField::rate_at`] at the camera
//!   times the cover's [`crate::rain_cover::RainCover::exposure_at_level`] there (the level-aware
//!   answer: under a measured deck or balcony its real slab), asked along the streaks'
//!   own slant ([`crate::rain_cover::local_slant`], as the ground and the cover's rays ask), a
//!   place the cover does not know counting as [`UNKNOWN_OPEN`] open and a known blocked one as
//!   blocked ([`exposed`]). The film wets in tens of seconds ([`FILM_WET_SECS`]) and dries over
//!   minutes ([`FILM_DRY_SECS`]); drops come within seconds and run off within a minute; indoors
//!   or under known cover, rain or none, both dry [`SHELTER_DRY_GAIN`] times faster. Under water
//!   everything is soaked, and comes out dripping.
//! - **Which weapon** ([`GearWet`]): each weapon keeps its own wetness by its form id, the one in
//!   hand with its weapon out wetting ([`in_hand`]: the model drawn in the first-person hand, by
//!   its shapes' [`GearPart::Weapon`] id, any record of any plugin; combat's id only when no model
//!   is drawn), every other drying; a weapon never wet, or dry again, is not
//!   kept, and at most [`KEPT`] are. Switching weapons moves no water from one to the other, and a
//!   holstered weapon dries at its own pace. The Pip-Boy wets with the arm ([`PIPBOY_SHARE`]); the
//!   arms' film is a share of the Pip-Boy's ([`SKIN_SHARE`]).
//! - **To the GPU**: one pair of vectors in the frame's globals (vendored bevy_render globals.rs
//!   `NvfGear`), read only by the main pass of first-person shapes (nvf_assets nif_material.wesl
//!   under `NVF_GEAR_WET`). No material is written as the gear wets or dries. What part of the
//!   gear a mesh is rides on its [`MeshTag`] ([`Kind::tag`]), set once from [`GearPart`], which
//!   player_body.rs puts on the first-person weapon's and arms' shapes, and from the material: no
//!   tag on glass, lenses, reticles, the Pip-Boy's screen, glare, glows and needle, unlit, blended,
//!   refracting or wholly glowing shapes ([`kind_for`]).
//! - **The screen's glass** (weather_options.rs row `pipboy-droplets`, [`screen_glass`]): before the
//!   row the Pip-Boy's screen stayed as it was in any rain (it is drawn unlit, so a film, a
//!   roughness or a normal would not show on it, and it carries no tag). With the row on, the
//!   Pip-Boy's own drops are also published for its glass (`NvfGear::screen`: x the drops, y the
//!   runs, which start from [`SCREEN_RUN_FROM`] of the drops, sooner than on the casing), and
//!   the screen's shader (nif_material.wesl under `PIPBOY_SCREEN`, gear_wet.wesl
//!   `nvf_gear_screen`) lays drops and running beads on the picture's coordinates: the picture
//!   is read a little aside under each, as through a lens, with a darker rim and a glint. No
//!   store, timer or system of its own; the row off, zeros, and the shader's test skips it
//!   [design: an NVForever approximation].
//! - **Not the body**: the third-person body, NPCs, companions and creatures are actor_wet.rs's;
//!   a shape with a [`GearPart`] is never one of its shapes and the first-person pipelines never
//!   take its shader def, so nothing is wet twice.
//! - **Kept, reset, off**: a trip indoors and back keeps it; a travel that stays outdoors or
//!   another worldspace starts dry ([`PlaceTrack`]); a loaded save starts the program again, so
//!   dry. Advanced weather off: nothing kept, zeros written, and the shader's first test skips it.
//!
//! Test aid `NVF_GEAR_WET`: `0` off, `full` everything soaked, a number 0-1 film and drops held at
//! it (the weapon drawn and the Pip-Boy alike). Log lines: `gear wet: ...` on each change by a
//! tenth (with the weapon `in hand` the rain wets), `gear wet: weapon X out but no first-person
//! weapon shape drawn` (once a weapon), `gear wet: reset (...)`, `gear wet: off (...)`.
//!
//! Cost [design, not measured]: on the CPU one cover query and a few exponentials a frame, and the
//! gear's shapes looked at only in a frame one comes, changes material or waits for it to load
//! (`tag_parts`); with Advanced weather off, one test and nothing written while dry. On the
//! GPU, in the first-person main pass only: one tag read and a compare per pixel while dry; while
//! wet, on the gear's pixels, five small integer hashes and some arithmetic; no texture reads.
//! The screen's glass: one more uniform test a screen pixel while its two amounts are 0; with
//! water on it, eight small integer hashes and some arithmetic on the screen's pixels, and the
//! picture's own nine reads at a moved place (none added).

use crate::fly::FlyCam;
use crate::pipboy_arm::PipBoyPart;
use crate::rain_cover::{Exposure, RainCover};
use crate::rain_haze::RainField;
use crate::rain_wet::{relax, Place, PlaceTrack};
use crate::sky::SkyState;
use bevy::asset::{load_internal_asset, uuid_handle};
use bevy::mesh::MeshTag;
use bevy::prelude::*;
use bevy::render::globals::NvfGear;
use nvf_assets::actor::ShapeName;
use nvf_assets::nif_material::NifMaterial;
use nvf_play::combat::Combat;
use nvf_play::control::PlayerControl;
use nvf_play::phys::cells::Space;
use nvf_play::phys::PhysState;

const SHADER: Handle<Shader> = uuid_handle!("3d7c1e52-9a4b-4f86-b1d0-6e2f8a937c15");

/// Seconds for the film to come within 1/e of soaked in full rain, and of dry out of it [design:
/// wet in tens of seconds, dry over minutes].
pub const FILM_WET_SECS: f32 = 25.0;
pub const FILM_DRY_SECS: f32 = 150.0;
/// The same for the drops [design: they come in seconds and run off within a minute].
pub const DROPS_WET_SECS: f32 = 6.0;
pub const DROPS_DRY_SECS: f32 = 45.0;
/// Indoors or under known cover, drying is this many times faster [design].
pub const SHELTER_DRY_GAIN: f32 = 2.0;
/// A place the cover does not know is taken as this open to the rain [design: a little, so an
/// unmapped roof does not soak the gear].
pub const UNKNOWN_OPEN: f32 = 0.25;
/// The Pip-Boy's share of the rain the weapon in hand takes [design: the forearm hangs half turned
/// away].
pub const PIPBOY_SHARE: f32 = 0.8;
/// The arms' film, a share of the Pip-Boy's [design: skin and cloth show little].
pub const SKIN_SHARE: f32 = 0.5;
/// Below this in both film and drops a store counts as dry and is dropped [design].
pub const GONE: f32 = 0.003;
/// At most this many weapons are kept [design].
pub const KEPT: usize = 12;
/// The drops' and the streaks' clocks wrap here (gear_wet.wesl `NVF_GEAR_DROP_WRAP`,
/// `NVF_GEAR_STREAK_WRAP`): each pattern turns a whole number of times a wrap.
pub const DROP_WRAP: f64 = 256.0;
pub const STREAK_WRAP: f64 = 64.0;
/// Streaks run this fast, against full rain, with the rain stopped and water still on [design].
pub const STREAK_IDLE: f32 = 0.35;
/// On the screen's glass beads start running once the Pip-Boy's drops pass this, and all run by
/// the time the drops are whole [design: smooth glass sheds water sooner than the casing, whose
/// beads wait for gear_wet.wesl `NVF_GEAR_RUN_FROM`].
pub const SCREEN_RUN_FROM: f32 = 0.2;
/// The high half of a gear part's mesh tag (gear_wet.wesl `NVF_GEAR_TAG_BASE`); the low half is
/// its [`Kind`].
pub const TAG_BASE: u32 = 0x4757_0000;
/// A shape without a glow map whose emitted light is brighter than this is taken as a glow, and
/// left dry [design].
pub const WHOLE_GLOW: f32 = 0.08;

/// gear_wet.wesl's constants (the tests compare them).
#[cfg(test)]
pub const DARKEN: f32 = 0.4;
#[cfg(test)]
pub const SEALED_ROUGH: f32 = 0.2;
#[cfg(test)]
pub const POROUS_KEEP: f32 = 0.7;
#[cfg(test)]
pub const POROUS_FROM: f32 = 0.35;
#[cfg(test)]
pub const POROUS_TO: f32 = 0.85;
#[cfg(test)]
pub const DROP_ROUGH: f32 = 0.08;
/// gear_wet.wesl's running beads and the water on strong reflectors (the tests compare them).
#[cfg(test)]
pub mod runs {
    pub const RUN_FROM: f32 = 0.4;
    pub const RUN_SPREAD: f32 = 0.35;
    pub const RUN_SHARE: f32 = 0.5;
    pub const RUN_COLUMN: f32 = 1.1;
    pub const RUN_PERIOD: f32 = 12.0;
    pub const RUN_RADIUS: f32 = 0.14;
    pub const RUN_RADIUS_LARGE: f32 = 0.24;
    pub const RUN_STRETCH: f32 = 1.35;
    pub const RUN_TRAIL: f32 = 3.5;
    pub const RUN_TRAIL_WIDTH: f32 = 0.3;
    pub const RUN_STEEP_FROM: f32 = 0.35;
    pub const RUN_FAST: f32 = 0.75;
    pub const RUN_TURNS: u32 = 8;
    pub const RUN_TURNS_SPAN: u32 = 12;
    pub const PX_FROM: f32 = 0.75;
    pub const PX_TO: f32 = 2.0;
    pub const STRONG_FROM: f32 = 0.08;
    pub const STRONG_TO: f32 = 0.3;
    pub const STRONG_KEEP: f32 = 0.75;
    pub const RIM_DARK: f32 = 0.45;
    pub const CAP_GREY: f32 = 0.16;
    pub const CAP_SHARE: f32 = 0.6;

    /// `nvf_gear_apply`'s colour where water `water` stands at `out_r` from its middle (0..1)
    /// on a surface of colour `base` (one channel), the porous darkening left out.
    pub fn bead_colour(base: f32, water: f32, out_r: f32) -> f32 {
        let smooth = |a: f32, b: f32, x: f32| {
            let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        let rim = water * smooth(0.55, 0.9, out_r);
        let cap = water * (1.0 - smooth(0.15, 0.6, out_r));
        let dark = base * (1.0 - RIM_DARK * rim);
        dark + (dark.max(CAP_GREY) - dark) * CAP_SHARE * cap
    }

    /// gear_wet.wesl `nvf_gear_runs`'s `behind`: world units above a run's head, 0..RUN_PERIOD,
    /// at `fall` units down the face, for a column turning `turns` times a wrap at `speed`.
    pub fn behind(clock: f64, turns: f64, speed: f64, fall: f64, phase: f64) -> f64 {
        (clock * turns * speed / super::STREAK_WRAP - fall / f64::from(RUN_PERIOD) + phase).rem_euclid(1.0) * f64::from(RUN_PERIOD)
    }

    /// `nvf_gear_runs`'s `here` before the steepness: how much a column whose join hash is `ky`
    /// runs with `amount` drops (0..1).
    pub fn joined(amount: f32, ky: f32) -> f32 {
        let joins = RUN_FROM + RUN_SPREAD * ky;
        let t = ((amount - joins) / 0.08).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    /// `nvf_gear_apply`'s roughness where water stands whole on a surface of roughness `rough`
    /// and F0 `f0`.
    pub fn water_rough(rough: f32, f0: f32) -> f32 {
        let t = ((f0 - STRONG_FROM) / (STRONG_TO - STRONG_FROM)).clamp(0.0, 1.0);
        let strong = t * t * (3.0 - 2.0 * t);
        let goal = super::DROP_ROUGH + (super::DROP_ROUGH.max(rough * STRONG_KEEP) - super::DROP_ROUGH) * strong;
        rough.min(goal)
    }
}

/// What a first-person shape is, as the rain sees it; put on by player_body.rs.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum GearPart {
    /// A shape of the weapon model in hand, and the weapon's form id.
    Weapon(u32),
    /// A shape of the Pip-Boy on the arm.
    PipBoy,
    /// The arms' skin, gloves and sleeves.
    Skin,
}

/// The part of a first-person arms rig whose model is `model`: the Pip-Boy's, or skin and
/// sleeves.
pub fn arm_part(model: &str) -> GearPart {
    if model.to_ascii_lowercase().contains("pipboy") {
        GearPart::PipBoy
    } else {
        GearPart::Skin
    }
}

/// How a tagged shape is wet (gear_wet.wesl `NVF_GEAR_WEAPON`, `_PIPBOY`, `_SKIN`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Film, drops and streaks laid on the model's own axes.
    Weapon = 1,
    /// Film, drops and streaks laid on the texture's coordinates (a skinned part).
    PipBoy = 2,
    /// A light film only.
    Skin = 3,
}

impl Kind {
    pub fn tag(self) -> u32 {
        TAG_BASE | self as u32
    }
}

/// A shape name that says the shape is see-through or a sight's mark [design] (actor_wet.rs
/// leaves such shapes of actors dry too).
pub fn clear_part(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["lens", "glass", "reticle", "crosshair", "screen", "glow", "scopeview"].iter().any(|w| n.contains(w))
}

/// Whether material `m` can take water: lit, opaque or alpha-tested, not refracting, not the
/// Pip-Boy's menus, not adding light, not glowing as a whole.
pub fn solid(m: &NifMaterial) -> bool {
    let e = m.base.emissive;
    let glowing = m.base.emissive_texture.is_none() && 0.2126 * e.red + 0.7152 * e.green + 0.0722 * e.blue > WHOLE_GLOW;
    let opaque = matches!(m.base.alpha_mode, AlphaMode::Opaque | AlphaMode::Mask(_) | AlphaMode::AlphaToCoverage);
    let s = &m.extension;
    !m.base.unlit && opaque && !glowing && !s.refract && !s.pipboy_screen && !s.add_linear
}

/// How shape `part` (named `shape`, the Pip-Boy part `pip`) on material `m` is wet; `None` dry.
pub fn kind_for(part: GearPart, shape: Option<&str>, pip: Option<PipBoyPart>, m: &NifMaterial) -> Option<Kind> {
    if pip.is_some_and(|p| matches!(p, PipBoyPart::Screen | PipBoyPart::ScreenLit | PipBoyPart::Glare | PipBoyPart::Glow(_) | PipBoyPart::Needle)) {
        return None;
    }
    if shape.is_some_and(clear_part) || !solid(m) {
        return None;
    }
    Some(match part {
        GearPart::Weapon(_) => Kind::Weapon,
        GearPart::PipBoy => Kind::PipBoy,
        GearPart::Skin => Kind::Skin,
    })
}

/// One thing's wetness (module notes), each 0..1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Store {
    pub film: f32,
    pub drops: f32,
}

impl Store {
    pub const DRY: Store = Store { film: 0.0, drops: 0.0 };
    pub const FULL: Store = Store { film: 1.0, drops: 1.0 };

    /// `dt` seconds on with `rain` (0..1, reaching it) held, `sheltered` drying faster.
    pub fn step(self, rain: f32, sheltered: bool, dt: f32) -> Store {
        let rain = unit(rain);
        let gain = if sheltered { SHELTER_DRY_GAIN } else { 1.0 };
        let (film, _) = relax(self.film, rain / FILM_WET_SECS, (1.0 - rain) * gain / FILM_DRY_SECS, dt);
        let (drops, _) = relax(self.drops, rain / DROPS_WET_SECS, (1.0 - rain) * gain / DROPS_DRY_SECS, dt);
        Store { film, drops }
    }

    pub fn gone(&self) -> bool {
        self.film < GONE && self.drops < GONE
    }
}

fn unit(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// The rain reaching the player: `rate` falling there, as open as the cover's exposure `e`
/// measured it over the part it knows at any confidence level (a known blocked path stays
/// blocked), the part it does not know taken as [`UNKNOWN_OPEN`], counted once
/// (`Exposure::share`); the rule rain_ground.rs `open_share` takes with its own unknown share.
pub fn reaching(rate: f32, e: Exposure) -> f32 {
    unit(rate) * e.share(UNKNOWN_OPEN)
}

/// What the player's place gives the gear, from the rain `rate` falling there and the cover's
/// exposure `e`: the rain reaching it ([`reaching`]), and whether known cover is over it (known
/// whole, measured blocked), which dries the gear faster whether or not rain falls now.
pub fn exposed(rate: f32, e: Exposure) -> (f32, bool) {
    (reaching(rate, e), e.known() >= 1.0 && e.measured < 0.5)
}

/// What the Pip-Boy's screen glass gets (`NvfGear::screen`; gear_wet.wesl `nvf_gear_screen`) from
/// the Pip-Boy's own store `pipboy`, the Droplets on the Pip-Boy screen row `on`: x its drops, y
/// its runs (0 up to [`SCREEN_RUN_FROM`] of the drops, 1 with the drops whole), z and w unused.
/// The row off: zeros, and the screen's shader skips it at its first test.
pub fn screen_glass(pipboy: Store, on: bool) -> Vec4 {
    if !on {
        return Vec4::ZERO;
    }
    let drops = unit(pipboy.drops);
    Vec4::new(drops, unit((drops - SCREEN_RUN_FROM) / (1.0 - SCREEN_RUN_FROM)), 0.0, 0.0)
}

/// What the gear is out in this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Weather {
    /// The rain reaching the player, 0..1 ([`reaching`]).
    pub rain: f32,
    /// Indoors, or under cover the grid knows.
    pub sheltered: bool,
    /// The camera under water.
    pub submerged: bool,
}

/// Every weapon's wetness and the Pip-Boy's, and the patterns' clocks (module notes).
#[derive(Resource, Clone, Debug, Default)]
pub struct GearWet {
    /// The weapons wet lately, by form id; at most [`KEPT`].
    weapons: Vec<(u32, Store)>,
    pub pipboy: Store,
    /// The drops' and the streaks' clocks, within [`DROP_WRAP`] and [`STREAK_WRAP`].
    clocks: (f64, f64),
}

impl GearWet {
    /// The wetness of weapon `form` (dry when not kept).
    pub fn weapon(&self, form: u32) -> Store {
        self.weapons.iter().find(|(f, _)| *f == form).map_or(Store::DRY, |(_, s)| *s)
    }

    /// How many weapons are kept.
    pub fn kept(&self) -> usize {
        self.weapons.len()
    }

    /// Everything dry (the clocks run on).
    pub fn clear(&mut self) {
        self.weapons.clear();
        self.pipboy = Store::DRY;
    }

    pub fn is_dry(&self) -> bool {
        self.weapons.is_empty() && self.pipboy == Store::DRY
    }

    /// `dt` seconds on in `w`, the weapon `held` out in the hand (form id).
    pub fn step(&mut self, held: Option<u32>, w: Weather, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        if w.submerged {
            for (_, s) in &mut self.weapons {
                *s = Store::FULL;
            }
            if let Some(f) = held.filter(|f| !self.weapons.iter().any(|(g, _)| g == f)) {
                self.weapons.push((f, Store::FULL));
            }
            self.pipboy = Store::FULL;
        } else {
            for (form, s) in &mut self.weapons {
                let rain = if Some(*form) == held { w.rain } else { 0.0 };
                *s = s.step(rain, w.sheltered, dt);
            }
            if let Some(f) = held.filter(|f| w.rain > 0.0 && !self.weapons.iter().any(|(g, _)| g == f)) {
                self.weapons.push((f, Store::DRY.step(w.rain, w.sheltered, dt)));
            }
            self.pipboy = self.pipboy.step(w.rain * PIPBOY_SHARE, w.sheltered, dt);
        }
        // What the rain is on now is kept from its first drop: one short frame wets it by less than
        // [`GONE`], and dropping it then would keep it dry for good.
        let raining = unit(w.rain) > 0.0;
        self.weapons.retain(|(f, s)| !s.gone() || (raining && Some(*f) == held));
        if self.pipboy.gone() && !raining {
            self.pipboy = Store::DRY;
        }
        while self.weapons.len() > KEPT {
            let driest = self
                .weapons
                .iter()
                .enumerate()
                .filter(|(_, (f, _))| Some(*f) != held)
                .min_by(|(_, (_, a)), (_, (_, b))| (a.film + a.drops).total_cmp(&(b.film + b.drops)))
                .map(|(i, _)| i);
            match driest {
                Some(i) => {
                    self.weapons.swap_remove(i);
                }
                None => break,
            }
        }
        // New drops come while it rains; water left on runs down more slowly once it stops.
        let flow = if w.submerged { 1.0 } else { unit(w.rain) };
        let water = self.weapons.iter().map(|(_, s)| s.drops).fold(self.pipboy.drops, f32::max);
        let (drop_clock, streak_clock) = self.clocks;
        self.clocks = (
            (drop_clock + f64::from(flow * dt)).rem_euclid(DROP_WRAP),
            (streak_clock + f64::from((STREAK_IDLE + (1.0 - STREAK_IDLE) * flow) * water * dt)).rem_euclid(STREAK_WRAP),
        );
    }

    /// What the shaders get, the weapon model `shown` in the hand (form id); the screen's glass
    /// by the Droplets on the Pip-Boy screen row as it is now (weather_options.rs).
    pub fn published(&self, shown: Option<u32>, aid: Aid) -> NvfGear {
        self.published_with(shown, aid, crate::weather_options::on(crate::weather_options::Choice::PipboyDroplets))
    }

    /// [`Self::published`] with the Droplets on the Pip-Boy screen row given (`glass`).
    pub fn published_with(&self, shown: Option<u32>, aid: Aid, glass: bool) -> NvfGear {
        let (weapon, pipboy) = match aid {
            Aid::Held(v) => {
                let v = unit(v);
                (Store { film: v, drops: v }, Store { film: v, drops: v })
            }
            _ => (shown.map_or(Store::DRY, |f| self.weapon(f)), self.pipboy),
        };
        NvfGear {
            wet: Vec4::new(weapon.film, weapon.drops, pipboy.film, pipboy.drops),
            clock: Vec4::new(self.clocks.0 as f32, self.clocks.1 as f32, pipboy.film * SKIN_SHARE, 0.0),
            screen: screen_glass(pipboy, glass),
        }
    }
}

/// The test aid `NVF_GEAR_WET`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Aid {
    None,
    Off,
    /// Film and drops held at this.
    Held(f32),
}

pub fn parse_aid(value: Option<&str>) -> Aid {
    let Some(v) = value.map(|v| v.trim().to_ascii_lowercase()) else { return Aid::None };
    match v.as_str() {
        "off" => Aid::Off,
        "full" => Aid::Held(1.0),
        _ => match v.parse::<f32>() {
            Ok(x) if x.is_finite() && x <= 0.0 => Aid::Off,
            Ok(x) if x.is_finite() => Aid::Held(x.min(1.0)),
            _ => Aid::None,
        },
    }
}

static AID: std::sync::LazyLock<Aid> = std::sync::LazyLock::new(|| parse_aid(std::env::var("NVF_GEAR_WET").ok().as_deref()));

/// The test view `NVF_GEAR_WET_VIEW` (gear_wet.wesl `NVF_GEAR_VIEW_*`, in the clock vector's w):
/// the wet gear's pixels drawn as what the shader decided, to tell a gate from a look in a
/// picture. Off unless set; with no wetness nothing is drawn differently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    None = 0,
    /// Red the weapon, green the Pip-Boy, blue the arms.
    Kind = 1,
    /// The large drops' cells as a checker (magenta: no pattern frame).
    Cells = 2,
    /// The standing water, white where whole.
    Water = 3,
}

pub fn parse_view(value: Option<&str>) -> View {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("kind") => View::Kind,
        Some("cells") => View::Cells,
        Some("water") => View::Water,
        _ => View::None,
    }
}

static VIEW: std::sync::LazyLock<View> = std::sync::LazyLock::new(|| parse_view(std::env::var("NVF_GEAR_WET_VIEW").ok().as_deref()));

pub struct GearWetPlugin;

impl Plugin for GearWetPlugin {
    fn build(&self, app: &mut App) {
        load_internal_asset!(app, SHADER, "gear_wet.wesl", |s, _| Shader::from_wesl(s, "embedded://nvforever/gear_wet.wesl"));
        nvf_assets::nif_material::enable_gear_wet();
        app.init_resource::<GearWet>()
            .init_resource::<NvfGear>()
            .add_systems(PostUpdate, (tag_parts, integrate.after(crate::rain_haze::follow_weather)));
    }
}

/// A gear part tagged for its present part and material.
#[derive(Component)]
struct Tagged;

/// The gear parts to tag: a part new or changed, a material that is another (a Stealth Boy's
/// copy, a texture swap), and one whose material had not loaded when last looked at. A frame
/// with none of these looks at no part.
type Retag = Or<(Changed<GearPart>, Changed<MeshMaterial3d<NifMaterial>>, Without<Tagged>)>;

/// Each gear part's mesh tag from its part and material, set when the part comes and again
/// whenever its material is another ([`Retag`]); nothing on an idle frame.
#[allow(clippy::type_complexity)]
fn tag_parts(
    mut commands: Commands,
    materials: Res<Assets<NifMaterial>>,
    parts: Query<(Entity, &GearPart, &MeshMaterial3d<NifMaterial>, Option<&ShapeName>, Option<&PipBoyPart>, Option<&MeshTag>, Has<Tagged>), Retag>,
) {
    for (entity, part, material, name, pip, tag, tagged) in &parts {
        let Some(m) = materials.get(material.0.id()) else {
            // Not loaded yet: left untagged, so it is looked at again until it is.
            if tagged {
                commands.entity(entity).remove::<Tagged>();
            }
            continue;
        };
        let want = kind_for(*part, name.map(|n| n.0.as_str()), pip.copied(), m).map_or(0, Kind::tag);
        if tag.map_or(0, |t| t.value) != want {
            commands.entity(entity).insert(MeshTag::new(want));
        }
        if !tagged {
            commands.entity(entity).insert(Tagged);
        }
    }
}

/// What [`integrate`] keeps between frames.
#[derive(Default)]
struct Track {
    place: PlaceTrack,
    /// What was last logged: the weapon shown, film and drops of it and of the Pip-Boy in tenths.
    told: Option<(Option<u32>, [i32; 4])>,
    off_told: Option<&'static str>,
    started: bool,
    /// The game clock last frame (its source, hours): a wait or a sleep dries or soaks the gear in
    /// one step, as the ground (rain_wet.rs `skipped_secs`).
    clock: Option<(Option<u64>, f64)>,
    /// The weapon last said to be out with no first-person model drawn.
    unseen_told: Option<u32>,
}

/// The weapon the rain wets this frame (form id): with a weapon out, the model drawn in the
/// first-person hand, `shown` (its [`GearPart::Weapon`] form id, any record of any plugin,
/// one-handed or two), which is the one whose water the shaders are given ([`GearWet::published`]);
/// only with no model drawn, what combat says is in use, `combat`. None while holstered.
/// Combat first, as before, wetted a store no shape showed whenever the two ids differed.
pub fn in_hand(out: bool, shown: Option<u32>, combat: Option<u32>) -> Option<u32> {
    if out {
        shown.or(combat)
    } else {
        None
    }
}

/// Each frame: the rain reaching the player into every store, on the virtual clock (a pause holds
/// it); reset on another world; zeros with Advanced weather off or the aid's off.
#[allow(clippy::type_complexity)]
fn integrate(
    (sky, field, cover, submerged): (Option<Res<SkyState>>, Option<Res<RainField>>, Option<Res<RainCover>>, Option<Res<crate::underwater::CameraSubmerged>>),
    (phys, control, combat, wind): (Option<Res<PhysState>>, Option<Res<PlayerControl>>, Option<Res<Combat>>, Option<Res<crate::wind_field::WindState>>),
    time: Res<Time<Virtual>>,
    (cams, parts): (Query<&GlobalTransform, With<FlyCam>>, Query<&GearPart>),
    (mut gear, mut out): (ResMut<GearWet>, ResMut<NvfGear>),
    mut track: Local<Track>,
) {
    let aid = *AID;
    if !track.started {
        track.started = true;
        if aid != Aid::None {
            info!("test aid NVF_GEAR_WET: gear wetness {aid:?}");
        }
        if *VIEW != View::None {
            info!("test aid NVF_GEAR_WET_VIEW: the wet gear drawn as {:?}", *VIEW);
        }
    }
    let off = if aid == Aid::Off {
        Some("NVF_GEAR_WET=0")
    } else if !crate::wind_field::advanced() {
        Some("Advanced weather off")
    } else {
        None
    };
    if let Some(why) = off {
        if track.off_told != Some(why) {
            info!("gear wet: off ({why})");
            track.off_told = Some(why);
            track.told = None;
        }
        if !gear.is_dry() {
            gear.clear();
        }
        out.set_if_neq(NvfGear::default());
        track.clock = None;
        return;
    }
    track.off_told = None;
    let skipped = sky.as_deref().map_or(0.0, |s| {
        let now = (s.clock_source(), s.clock_hours());
        let secs = crate::rain_wet::skipped_secs(track.clock, now, time.delta_secs());
        track.clock = Some(now);
        secs
    });
    let place = phys.as_deref().map(|p| Place { outdoors: matches!(p.space, Space::Exterior), worldspace: p.worldspace, travel: p.travel_serial });
    if place.is_some_and(|p| track.place.moved(p)) {
        info!("gear wet: reset (another world or a travel)");
        gear.clear();
    }
    let indoors = sky.as_deref().is_some_and(|s| s.interior.is_some()) || place.is_some_and(|p| !p.outdoors);
    let cam = cams.single().ok().map(GlobalTransform::translation);
    let (rain, covered) = match cam {
        Some(at) if !indoors => {
            // The rain alone: snow and ash leave the gear dry, as the ground (rain_wet.rs).
            let rate = field.as_deref().map_or(0.0, |f| sky.as_deref().map_or(0.0, crate::rain_streaks::rain_intensity) * f.share_at(at));
            // Asked along the streaks' own slant, as the ground and the cover's rays are, by the
            // level-aware answer (one call a frame): under a deck or a balcony the measured slab
            // shelters the player, the rain blown in under its rim still reaches them.
            let slant = crate::rain_cover::local_slant(sky.as_deref(), wind.as_deref());
            let e = cover.as_deref().map_or(Exposure::UNKNOWN, |c| c.exposure_at_level(at, slant));
            exposed(rate, e)
        }
        _ => (0.0, false),
    };
    let weather = Weather { rain, sheltered: indoors || covered, submerged: submerged.is_some_and(|s| s.0) };
    let shown = parts.iter().find_map(|p| match p {
        GearPart::Weapon(f) => Some(*f),
        _ => None,
    });
    let out_now = control.as_deref().is_some_and(|c| c.weapon_out);
    let combat_weapon = combat.as_deref().and_then(Combat::player_weapon).map(|f| f.0);
    let held = in_hand(out_now, shown, combat_weapon);
    // A weapon out with no first-person model tagged: nothing of it can show the water (said
    // once a weapon; see player_body.rs's `player weapon model (First person)` lines).
    let unseen = if out_now && shown.is_none() { combat_weapon } else { None };
    if unseen != track.unseen_told {
        if let Some(f) = unseen {
            info!("gear wet: weapon {f:08X} out but no first-person weapon shape drawn: it wets unseen");
        }
        track.unseen_told = unseen;
    }
    gear.step(held, weather, time.delta_secs() + skipped);
    let mut next = gear.published(shown, aid);
    next.clock.w = *VIEW as u32 as f32;
    out.set_if_neq(next);
    let tenths = next.wet.to_array().map(|v| (v * 10.0).round() as i32);
    // Dry from the start: nothing to tell.
    if track.told.is_none() && tenths == [0; 4] {
        track.told = Some((shown, tenths));
    }
    if track.told.is_some_and(|t| t.1 != tenths || (t.0 != shown && tenths != [0; 4])) {
        info!(
            "gear wet: weapon {} film {:.2} drops {:.2}, Pip-Boy film {:.2} drops {:.2} ({} kept, in hand {}, rain reaching {rain:.2}{})",
            shown.map_or("none".to_string(), |f| format!("{f:08X}")),
            next.wet.x,
            next.wet.y,
            next.wet.z,
            next.wet.w,
            gear.kept(),
            held.map_or("none".to_string(), |f| format!("{f:08X}")),
            if weather.sheltered { ", sheltered" } else { "" },
        );
        track.told = Some((shown, tenths));
    }
}

/// The film as gear_wet.wesl `nvf_gear_film` lays it: the colour's factor and the roughness.
#[cfg(test)]
pub fn film(rough: f32, metallic: f32, w: f32) -> (f32, f32) {
    let smooth = |a: f32, b: f32, x: f32| {
        let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let m = metallic.clamp(0.0, 1.0);
    let p = smooth(POROUS_FROM, POROUS_TO, rough) * (1.0 - 0.5 * m);
    let dark = 1.0 - DARKEN * w * p * (1.0 - m);
    let goal = SEALED_ROUGH + (rough * POROUS_KEEP - SEALED_ROUGH) * p;
    (dark, rough.min(rough + (goal - rough) * w))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::shader::ShaderDefVal;

    const RAIN: Weather = Weather { rain: 1.0, sheltered: false, submerged: false };
    const CLEAR: Weather = Weather { rain: 0.0, sheltered: false, submerged: false };
    const COVER: Weather = Weather { rain: 0.0, sheltered: true, submerged: false };
    const A: u32 = 0x0001_0A01;
    const B: u32 = 0x0001_0B02;

    fn run(mut s: Store, fps: f32, secs: f32, rain: f32, sheltered: bool) -> Store {
        for _ in 0..(secs * fps).round() as usize {
            s = s.step(rain, sheltered, 1.0 / fps);
        }
        s
    }

    fn run_gear(g: &mut GearWet, held: Option<u32>, w: Weather, secs: f32) {
        for _ in 0..(secs * 60.0).round() as usize {
            g.step(held, w, 1.0 / 60.0);
        }
    }

    #[test]
    fn the_film_wets_in_tens_of_seconds_and_dries_over_minutes() {
        let ten = run(Store::DRY, 60.0, 10.0, 1.0, false);
        let minute = run(Store::DRY, 60.0, 60.0, 1.0, false);
        assert!(ten.film > 0.2 && ten.film < 0.5, "{ten:?}");
        assert!(minute.film > 0.85, "{minute:?}");
        assert!(ten.drops > 0.75, "drops come within seconds: {ten:?}");
        let minute_dry = run(Store::FULL, 60.0, 60.0, 0.0, false);
        let ten_dry = run(Store::FULL, 60.0, 600.0, 0.0, false);
        let twenty_dry = run(ten_dry, 60.0, 600.0, 0.0, false);
        assert!(minute_dry.film > 0.6, "still wet a minute after: {minute_dry:?}");
        assert!(minute_dry.drops < 0.3, "the drops run off first: {minute_dry:?}");
        assert!(ten_dry.film < 0.03, "nearly dry after ten minutes: {ten_dry:?}");
        assert!(twenty_dry.gone(), "dry after twenty: {twenty_dry:?}");
        // Light rain wets less in the end.
        let light = run(Store::DRY, 60.0, 900.0, 0.2, false);
        assert!(light.film > 0.3 && light.film < 0.9, "{light:?}");
    }

    #[test]
    fn the_stores_agree_at_any_frame_rate_and_a_hitch_lands_where_short_frames_do() {
        let story = |fps: f32| {
            let mut s = Store::DRY;
            [(30.0, 1.0, false), (20.0, 0.0, true), (40.0, 0.5, false), (200.0, 0.0, false)].map(|(secs, rain, cover)| {
                s = run(s, fps, secs, rain, cover);
                s
            })
        };
        let (a, b, c) = (story(30.0), story(60.0), story(144.0));
        for ((x, y), z) in a.iter().zip(&b).zip(&c) {
            for (p, q) in [(x, y), (y, z), (x, z)] {
                assert!((p.film - q.film).abs() < 1e-3 && (p.drops - q.drops).abs() < 1e-3, "{p:?} {q:?}");
            }
        }
        let long = Store::DRY.step(1.0, false, 30.0);
        let short = run(Store::DRY, 60.0, 30.0, 1.0, false);
        assert!((long.film - short.film).abs() < 1e-4 && (long.drops - short.drops).abs() < 1e-4, "{long:?} {short:?}");
        // The whole gear too, clocks included.
        let (mut g, mut h) = (GearWet::default(), GearWet::default());
        run_gear(&mut g, Some(A), RAIN, 20.0);
        for _ in 0..(20.0f32 * 144.0).round() as usize {
            h.step(Some(A), RAIN, 1.0 / 144.0);
        }
        assert!((g.weapon(A).film - h.weapon(A).film).abs() < 1e-3 && (g.pipboy.film - h.pipboy.film).abs() < 1e-3);
        assert!((g.clocks.0 - h.clocks.0).abs() < 1e-3, "{:?} {:?}", g.clocks, h.clocks);
    }

    #[test]
    fn shelter_and_indoors_dry_faster_and_wet_nothing() {
        let open = run(Store::FULL, 60.0, 90.0, 0.0, false);
        let under = run(Store::FULL, 60.0, 90.0, 0.0, true);
        assert!(under.film < open.film && under.drops <= open.drops, "{under:?} {open:?}");
        assert!(under.film > 0.2, "still drying over minutes under a roof: {under:?}");
        // Under a roof the cover knows: no rain reaches it, whatever falls.
        assert_eq!(reaching(1.0, Exposure::new(0.0, 1.0)), 0.0);
        assert_eq!(reaching(1.0, Exposure::new(1.0, 1.0)), 1.0);
        assert_eq!(reaching(0.8, Exposure::new(0.0, 0.0)), 0.8 * UNKNOWN_OPEN, "unknown counts as a little");
        assert_eq!(reaching(f32::NAN, Exposure::new(1.0, 1.0)), 0.0);
        // Between known and not only where the layer fades over a square not known (a confidence
        // under the stale level; every known level counts whole, rain_cover.rs `Exposure::known`).
        let fading = Exposure::new(1.0, crate::rain_cover::CONFIDENCE_STALE * 0.5);
        assert!(reaching(1.0, fading) < 1.0 && reaching(1.0, fading) > UNKNOWN_OPEN);
        // A blocked line fading at half over a square never sampled: half known blocked, half
        // unknown, the unknown share counted once: 12.5%, not the blend's 50%.
        let half = Exposure::blend(0.0, 0.5, 1.0, 0.0);
        assert_eq!(half.open, 0.5, "the shaders' blend counts the unknown half open");
        assert!((reaching(1.0, half) - 0.5 * UNKNOWN_OPEN).abs() < 1e-6, "{}", reaching(1.0, half));
        assert_eq!(exposed(1.0, half), (reaching(1.0, half), false), "half unknown: not known cover");
        // Indoors: no rain, sheltered.
        let mut g = GearWet::default();
        run_gear(&mut g, Some(A), RAIN, 30.0);
        let wet = g.weapon(A);
        run_gear(&mut g, Some(A), COVER, 30.0);
        assert!(g.weapon(A).film < wet.film && g.weapon(A).film > 0.0, "drying, not dry at once");
    }

    /// A known blocked path stays blocked at every confidence level, inferred and stale included,
    /// and known cover dries the gear faster whether or not rain falls; nothing known shelters
    /// nothing.
    #[test]
    fn known_cover_keeps_the_rain_off_and_dries_without_rain() {
        use crate::rain_cover::{CONFIDENCE_DOWN, CONFIDENCE_SLANT, CONFIDENCE_STALE};
        for confidence in [CONFIDENCE_SLANT, CONFIDENCE_DOWN, CONFIDENCE_STALE] {
            for rate in [1.0, 0.3, 0.0] {
                assert_eq!(exposed(rate, Exposure::new(0.0, confidence)), (0.0, true), "{confidence} {rate}");
            }
            assert_eq!(exposed(1.0, Exposure::new(1.0, confidence)), (1.0, false));
        }
        assert_eq!(exposed(0.8, Exposure::UNKNOWN), (0.8 * UNKNOWN_OPEN, false), "unknown: a little, not cover");
        // A minute under known cover after the rain: drier than out in the open for that minute.
        let wet = run(Store::FULL, 60.0, 1.0, 0.0, false);
        let (_, covered) = exposed(0.0, Exposure::new(0.0, CONFIDENCE_DOWN));
        let (under, open) = (run(wet, 60.0, 60.0, 0.0, covered), run(wet, 60.0, 60.0, 0.0, false));
        assert!(under.film < open.film && under.drops < open.drops, "{under:?} {open:?}");
    }

    #[derive(Resource, Default)]
    struct Visits(usize);

    /// Counts the parts [`tag_parts`] looks at this frame (the same filter).
    #[allow(clippy::type_complexity)]
    fn count_visits(mut visits: ResMut<Visits>, parts: Query<(), (With<GearPart>, With<MeshMaterial3d<NifMaterial>>, Retag)>) {
        visits.0 += parts.iter().count();
    }

    /// A part is tagged when it comes and again when its material changes; a material not loaded
    /// is waited for; an idle frame looks at no part.
    #[test]
    fn parts_are_tagged_when_they_change_and_an_idle_frame_looks_at_none() {
        let mut app = App::new();
        app.init_resource::<Assets<NifMaterial>>().init_resource::<Visits>().add_systems(Update, (tag_parts, count_visits));
        let plain = app.world_mut().resource_mut::<Assets<NifMaterial>>().add(material(|_| {}));
        let unlit = app.world_mut().resource_mut::<Assets<NifMaterial>>().add(material(|m| m.base.unlit = true));
        let tag = |app: &App, e: Entity| app.world().get::<MeshTag>(e).map(|t| t.value);
        let visits = |app: &App| app.world().resource::<Visits>().0;
        let e = app.world_mut().spawn((GearPart::Weapon(A), MeshMaterial3d(plain))).id();
        app.update();
        assert_eq!((tag(&app, e), visits(&app)), (Some(Kind::Weapon.tag()), 1));
        for _ in 0..5 {
            app.update();
        }
        assert_eq!(visits(&app), 1, "idle frames look at no part");
        app.world_mut().entity_mut(e).insert(MeshMaterial3d(unlit));
        app.update();
        assert_eq!((tag(&app, e), visits(&app)), (Some(0), 2), "an unlit copy: dry");
        // A material not loaded yet: looked at each frame until it is, then left alone.
        let waiting = Handle::<NifMaterial>::default();
        let f = app.world_mut().spawn((GearPart::PipBoy, MeshMaterial3d(waiting.clone()))).id();
        for _ in 0..3 {
            app.update();
        }
        assert_eq!((tag(&app, f), visits(&app)), (None, 5));
        app.world_mut().resource_mut::<Assets<NifMaterial>>().insert(waiting.id(), material(|_| {})).expect("a uuid id");
        app.update();
        assert_eq!(tag(&app, f), Some(Kind::PipBoy.tag()));
        let seen = visits(&app);
        app.update();
        assert_eq!(visits(&app), seen, "tagged: idle again");
    }

    #[test]
    fn switching_weapons_moves_no_water_and_the_holstered_one_dries_at_its_pace() {
        let mut g = GearWet::default();
        assert_eq!(g.weapon(A), Store::DRY, "a weapon never used starts dry");
        run_gear(&mut g, Some(A), RAIN, 40.0);
        let a = g.weapon(A);
        assert!(a.film > 0.7, "{a:?}");
        // Swap to B in the rain: B starts dry, A keeps its water and only dries.
        g.step(Some(B), RAIN, 1.0 / 60.0);
        assert!(g.weapon(B).film < 0.01, "{:?}", g.weapon(B));
        assert!(g.weapon(A).film > a.film * 0.99 && g.weapon(A).film < a.film, "{:?}", g.weapon(A));
        run_gear(&mut g, Some(B), RAIN, 20.0);
        assert!(g.weapon(A).film > 0.5, "holstered ages slowly: {:?}", g.weapon(A));
        // Swap back: A is as its own clock left it, not B's.
        let b = g.weapon(B);
        g.step(Some(A), CLEAR, 1.0 / 60.0);
        assert!(g.weapon(A).film > 0.5 && g.weapon(B).film <= b.film, "{:?} {:?}", g.weapon(A), g.weapon(B));
        // Weapon put away (none out): everything only dries.
        let before = (g.weapon(A), g.weapon(B));
        run_gear(&mut g, None, RAIN, 5.0);
        assert!(g.weapon(A).film < before.0.film && g.weapon(B).film < before.1.film);
        assert!(g.pipboy.film > 0.0, "the Pip-Boy is out in the rain all the same");
    }

    #[test]
    fn the_kept_weapons_are_bounded_and_dry_ones_are_dropped() {
        let mut g = GearWet::default();
        for i in 0..(KEPT as u32 + 8) {
            run_gear(&mut g, Some(100 + i), RAIN, 2.0);
            assert!(g.kept() <= KEPT);
            assert!(g.weapon(100 + i).film > 0.0, "the one in hand is never dropped");
        }
        assert_eq!(g.kept(), KEPT);
        // The driest went first: the newest are kept.
        assert!(g.weapon(100 + KEPT as u32 + 7).film > 0.0 && g.weapon(100).film == 0.0);
        // A weapon out in no rain is not kept at all.
        let mut h = GearWet::default();
        run_gear(&mut h, Some(A), CLEAR, 5.0);
        assert_eq!(h.kept(), 0);
        // Everything dries away to nothing kept.
        run_gear(&mut g, None, CLEAR, 1200.0);
        assert_eq!(g.kept(), 0);
        assert!(g.is_dry());
    }

    #[test]
    fn a_respawned_model_keeps_its_wetness_and_reset_or_off_dries_all() {
        let mut g = GearWet::default();
        run_gear(&mut g, Some(A), RAIN, 30.0);
        // (The screen's row given, not read from the process: the whole vectors are compared.)
        let with = g.published_with(Some(A), Aid::None, true);
        // The model is spawned again (a reload, a mod, a view switch): a frame without it shown.
        let none = g.published(None, Aid::None);
        assert_eq!((none.wet.x, none.wet.y), (0.0, 0.0), "no weapon drawn: nothing for one");
        assert_eq!(g.published_with(Some(A), Aid::None, true), with, "the same form, the same water");
        assert!(with.wet.x > 0.5 && with.wet.z > 0.4 && with.clock.z > 0.0);
        assert!((with.clock.z - with.wet.z * SKIN_SHARE).abs() < 1e-6);
        g.clear();
        assert!(g.is_dry());
        let dry = g.published(Some(A), Aid::None);
        assert_eq!((dry.wet, dry.clock.z), (Vec4::ZERO, 0.0), "dry: the shader's test leaves every pixel as it was");
    }

    /// The screen's glass: nothing with the row off (the shader's test skips it), the Pip-Boy's
    /// own drops with it on, beads running sooner than on the casing; no store of its own, and
    /// the rest of what is published is the same either way.
    #[test]
    fn the_screen_glass_takes_the_pipboys_drops_only_with_its_row_on() {
        for drops in [0.0f32, 0.1, 0.5, 1.0] {
            assert_eq!(screen_glass(Store { film: 1.0, drops }, false), Vec4::ZERO, "{drops}: the row off");
        }
        assert_eq!(screen_glass(Store::DRY, true), Vec4::ZERO, "dry: skipped too");
        assert_eq!(screen_glass(Store { film: 1.0, drops: 0.0 }, true), Vec4::ZERO, "a film alone does not show on the glass");
        let low = screen_glass(Store { film: 0.0, drops: SCREEN_RUN_FROM * 0.5 }, true);
        assert_eq!((low.x, low.y), (SCREEN_RUN_FROM * 0.5, 0.0), "few drops: none runs yet");
        let mid = screen_glass(Store { film: 0.0, drops: 0.6 }, true);
        assert!((mid.x - 0.6).abs() < 1e-6 && (mid.y - 0.5).abs() < 1e-6, "{mid:?}");
        assert_eq!(screen_glass(Store::FULL, true), Vec4::new(1.0, 1.0, 0.0, 0.0));
        let wild = screen_glass(Store { film: f32::NAN, drops: f32::NAN }, true);
        assert_eq!(wild, Vec4::ZERO, "no number: nothing");
        assert_eq!(screen_glass(Store { film: 0.0, drops: 7.0 }, true), Vec4::new(1.0, 1.0, 0.0, 0.0));
        const { assert!(SCREEN_RUN_FROM > 0.0 && SCREEN_RUN_FROM < runs::RUN_FROM) };
        // Published: the Pip-Boy's store, the aid's value where held; all else the same.
        let mut g = GearWet::default();
        run_gear(&mut g, Some(A), RAIN, 30.0);
        let (off, on) = (g.published_with(Some(A), Aid::None, false), g.published_with(Some(A), Aid::None, true));
        assert_eq!(off.screen, Vec4::ZERO);
        assert_eq!(on.screen, screen_glass(g.pipboy, true));
        assert!(on.screen.x > 0.7 && on.screen.y > 0.5 && on.screen.x == on.wet.w, "{:?}", on.screen);
        assert_eq!((off.wet, off.clock), (on.wet, on.clock), "nothing else changes with the row");
        assert_eq!(g.published_with(None, Aid::Held(0.4), true).screen.x, 0.4);
        assert_eq!(GearWet::default().published_with(None, Aid::None, true), NvfGear::default(), "dry: the default, as off");
        // The shader's side: one uniform test, the picture read once at the moved place, the red
        // ceiling and the grade's mark untouched, the screen still without a tag.
        let source = include_str!("gear_wet.wesl");
        assert!(source.contains("fn nvf_gear_screen(t: NvfGearUv, canvas: vec2<f32>, texels: vec2<f32>, amounts: vec2<f32>, clocks: vec4<f32>) -> NvfGearGlass {"));
        assert!(source.contains("let run_amount = select(0.0, mix(NVF_GEAR_RUN_FROM, 1.0, runs), runs > 0.0);"), "the runs' amount over the gear's own range");
        assert!(source.contains("return NvfGearGlass(-lens / per_uv, water, rim, glint);"), "bent toward the water's middle");
        let nif = include_str!("../../nvf-assets/src/nif_material.wesl");
        assert_eq!(nif.matches("if globals.nvf_gear_screen.x + globals.nvf_gear_screen.y > 0.0 {").count(), 2, "the frame's derivatives and the hook: the same uniform test");
        assert_eq!(nif.matches("pipboy_picture(in.instance_index, ").count(), 1, "one read of the picture, moved, never a second");
        assert!(nif.contains("var picture = pipboy_picture(in.instance_index, screen_at, screen_dx, screen_dy, surface.pipboy_a, surface.pipboy_b, in.position.xy);"));
        assert!(nif.contains("screen_at = clamp(screen_uv + screen_glass.bend, min(screen_uv, vec2(0.0)), max(screen_uv, glass_canvas));"), "held inside the canvas");
        assert!(nif.contains("@if(PIPBOY_SCREEN) out.color.r = min(out.color.r, 0.67);") && nif.contains("@if(PIPBOY_SCREEN) out.color.a = 0.25;"), "the ceiling and the mark stay");
        let globals = include_str!("../../vendor/bevy_render/src/globals.wesl");
        assert!(globals.contains("nvf_gear_screen: vec4<f32>,"));
        assert_eq!(kind_for(GearPart::PipBoy, None, Some(PipBoyPart::Screen), &material(|_| {})), None, "the screen takes no film: no tag");
    }

    /// The first frame's water is less than what counts as gone: it has to add up all the same, in
    /// light rain and at high frame rates.
    #[test]
    fn the_first_drops_add_up_at_any_frame_rate() {
        for fps in [60.0f32, 144.0, 500.0] {
            for rain in [1.0f32, 0.1] {
                let mut g = GearWet::default();
                g.step(Some(A), Weather { rain, ..CLEAR }, 1.0 / fps);
                assert!(g.weapon(A).gone() && g.kept() == 1, "{fps} {rain}");
                for _ in 0..(30.0 * fps) as usize {
                    g.step(Some(A), Weather { rain, ..CLEAR }, 1.0 / fps);
                }
                assert!(g.weapon(A).film > 0.05 && g.pipboy.film > 0.04, "{fps} {rain}: {:?} {:?}", g.weapon(A), g.pipboy);
            }
        }
    }

    #[test]
    fn under_water_soaks_everything_and_it_comes_out_dripping() {
        let mut g = GearWet::default();
        g.step(Some(A), Weather { submerged: true, ..CLEAR }, 0.1);
        assert_eq!((g.weapon(A), g.pipboy), (Store::FULL, Store::FULL));
        run_gear(&mut g, Some(A), CLEAR, 10.0);
        assert!(g.weapon(A).drops > 0.5 && g.weapon(A).film > 0.9);
    }

    #[test]
    fn the_stores_stay_within_0_and_1_and_the_clocks_wrap() {
        for s in [Store::DRY, Store::FULL, Store { film: f32::NAN, drops: 9.0 }] {
            for (rain, dt) in [(1.0, 1.0e6), (f32::NAN, 0.016), (5.0, 0.016), (0.5, f32::INFINITY), (0.5, -1.0)] {
                let n = s.step(rain, false, dt);
                assert!((0.0..=1.0).contains(&n.film) && (0.0..=1.0).contains(&n.drops), "{s:?} {rain} {dt}: {n:?}");
            }
        }
        let mut g = GearWet::default();
        g.step(Some(A), RAIN, f32::NAN);
        assert!(g.is_dry(), "no time, nothing moves");
        run_gear(&mut g, Some(A), RAIN, 300.0);
        assert!(g.clocks.0 >= 0.0 && g.clocks.0 < DROP_WRAP && g.clocks.1 >= 0.0 && g.clocks.1 < STREAK_WRAP);
        // The drops' clock stands still when no rain falls: drops stay where they are.
        let before = g.clocks.0;
        g.step(Some(A), CLEAR, 1.0);
        assert_eq!(g.clocks.0, before);
    }

    #[test]
    fn the_test_aid_reads() {
        assert_eq!(parse_aid(None), Aid::None);
        assert_eq!(parse_aid(Some("0")), Aid::Off);
        assert_eq!(parse_aid(Some(" Full ")), Aid::Held(1.0));
        assert_eq!(parse_aid(Some("0.4")), Aid::Held(0.4));
        assert_eq!(parse_aid(Some("7")), Aid::Held(1.0));
        assert_eq!(parse_aid(Some("x")), Aid::None);
        let g = GearWet::default();
        assert_eq!(g.published(None, Aid::Held(0.4)).wet, Vec4::splat(0.4));
        assert_eq!(g.published(None, Aid::Held(0.4)).clock.w, 0.0, "the test view is integrate's to set");
        assert_eq!(parse_view(None), View::None);
        assert_eq!(parse_view(Some(" Kind ")), View::Kind);
        assert_eq!(parse_view(Some("cells")), View::Cells);
        assert_eq!(parse_view(Some("water")), View::Water);
        assert_eq!(parse_view(Some("1")), View::None);
        assert_eq!([View::None, View::Kind, View::Cells, View::Water].map(|v| v as u32), [0, 1, 2, 3]);
    }

    /// A bead reads on any surface: its rim darker than the surface, its cap lit to a grey on a
    /// dark one and never darker on a light one; dry, nothing changes.
    #[test]
    fn a_bead_reads_on_dark_sealed_metal_and_light_paint() {
        use runs::*;
        for base in [0.03f32, 0.08, 0.3, 0.8] {
            assert_eq!(bead_colour(base, 0.0, 0.0), base, "no water: unchanged");
            assert_eq!(bead_colour(base, 0.0, 0.8), base);
            let (cap, rim) = (bead_colour(base, 1.0, 0.0), bead_colour(base, 1.0, 0.85));
            assert!(rim < base * 0.7, "{base}: the rim darkens, {rim}");
            assert!(cap >= base, "{base}: the cap is never darker, {cap}");
            assert!(cap > rim, "{base}: lit cap, dark rim");
        }
        // On dark gun metal (a linear albedo of 0.05) the cap is about twice as bright.
        assert!(bead_colour(0.05, 1.0, 0.0) > 0.1);
    }

    /// The weapon drawn in the hand is the one that wets and the one shown wet, whatever id combat
    /// holds (the tester's and the stock runs: the drawn weapon stayed dry while the Pip-Boy wet).
    #[test]
    fn the_weapon_drawn_in_hand_wets_whatever_combat_names() {
        assert_eq!(in_hand(true, Some(A), Some(B)), Some(A), "the model drawn, not combat's id");
        assert_eq!(in_hand(true, None, Some(B)), Some(B), "no model drawn: combat's");
        assert_eq!(in_hand(false, Some(A), Some(A)), None, "holstered");
        assert_eq!(in_hand(true, None, None), None);
        // A mod's weapon (a high load-order index), one-handed or two: the shape's form id.
        let modded = 0x2A01_0F3C;
        let mut g = GearWet::default();
        for _ in 0..(20 * 60) {
            g.step(in_hand(true, Some(modded), Some(A)), RAIN, 1.0 / 60.0);
        }
        let shown = g.published(Some(modded), Aid::None);
        assert!(shown.wet.x > 0.4 && shown.wet.y > 0.9, "{:?}", shown.wet);
        assert!((shown.wet.x - g.weapon(modded).film).abs() < 1e-6);
        assert_eq!(g.weapon(A), Store::DRY, "combat's other id kept no water");
    }

    /// The running beads (gear_wet.wesl `nvf_gear_runs`): whole turns a wrap at both speeds, the
    /// pattern moving down the face, steep faces twice as fast, columns joining from the drops'
    /// 0.4 and all running by 0.9, and a size that reads at 1706x960 under an upscaler too.
    #[test]
    fn beads_run_down_in_whole_turns_faster_on_steep_faces_and_read_on_screen() {
        use runs::*;
        let period = f64::from(RUN_PERIOD);
        for i in 0..RUN_TURNS_SPAN {
            let turns = f64::from(2 * (RUN_TURNS + i));
            for speed in [0.5, 1.0] {
                for fall in [0.0, 3.3, -7.9] {
                    let (a, b) = (behind(0.0, turns, speed, fall, 0.3), behind(STREAK_WRAP, turns, speed, fall, 0.3));
                    let gap = (a - b).abs();
                    assert!(gap < 1e-6 || (gap - period).abs() < 1e-6, "the wrap shows: {turns} {speed}: {a} {b}");
                }
                // The whole pattern moves down the face (the fall grows downward) at v units a
                // clock second.
                let v = turns * speed / STREAK_WRAP * period;
                let (now, later) = (behind(10.0, turns, speed, 2.0, 0.3), behind(10.05, turns, speed, 2.0 + v * 0.05, 0.3));
                let gap = (now - later).abs();
                assert!(v > 0.0 && (gap < 1e-6 || (gap - period).abs() < 1e-6), "{turns} {speed}: {now} {later}");
            }
        }
        // About 2 to 10 cm a second in full rain (the clock runs about 1 a second then).
        let slowest = f64::from(2 * RUN_TURNS) * 0.5 / STREAK_WRAP * period;
        let fastest = f64::from(2 * (RUN_TURNS + RUN_TURNS_SPAN - 1)) / STREAK_WRAP * period;
        assert!(slowest > 1.0 && fastest < 10.0, "{slowest} {fastest}");
        for ky in [0.0, 0.5, 0.999] {
            assert_eq!(joined(RUN_FROM, ky), 0.0, "nothing runs below the drops' {RUN_FROM}");
            assert_eq!(joined(0.9, ky), 1.0, "every column runs at the Pip-Boy's 0.9: {ky}");
        }
        assert!(joined(0.5, 0.0) > 0.99 && joined(0.5, 0.999) == 0.0, "more join as the drops grow");
        // A bead fits its column; a bead and its trail fit a period; the bounds are in order.
        let fits = [
            2.0 * RUN_RADIUS_LARGE < RUN_COLUMN,
            2.0 * RUN_RADIUS_LARGE * RUN_STRETCH + RUN_TRAIL < RUN_PERIOD,
            RUN_SHARE > 0.0 && RUN_SHARE < 1.0,
            PX_FROM < PX_TO,
            RUN_STEEP_FROM < RUN_FAST && RUN_FAST < 1.0,
        ];
        assert!(fits.iter().all(|&f| f), "{fits:?}");
        // 25 units from the eye, a vertical view of 46 degrees, 960 rows or an upscaler's 640:
        // bead and trail drawn whole, never a blob.
        for rows in [960.0f32, 640.0] {
            let footprint = 25.0 * 2.0 * 23.0f32.to_radians().tan() / rows;
            assert!(RUN_RADIUS / footprint >= PX_TO, "{rows}: {footprint}");
            assert!(2.0 * RUN_RADIUS * RUN_TRAIL_WIDTH / footprint >= PX_TO, "{rows}: the trail");
            assert!(2.0 * RUN_RADIUS_LARGE * RUN_STRETCH / footprint < 40.0, "{rows}: not a blob");
        }
    }

    /// Water on a strong reflector (a metal, a legacy chrome mask's F0 up to 0.5) keeps most of
    /// the reflector's own roughness, so a bead on a small glossy part (a hammer) does not mirror
    /// the sun white; on paint the water's own gloss. Never rougher than dry.
    #[test]
    fn water_on_a_strong_reflector_keeps_most_of_its_width() {
        use runs::*;
        for rough in [0.05, 0.12, 0.3, 0.6, 0.9] {
            for f0 in [0.02, 0.04, 0.1, 0.2, 0.5, 1.0] {
                let r = water_rough(rough, f0);
                assert!(r <= rough && r >= DROP_ROUGH.min(rough), "{rough} {f0}: {r}");
            }
        }
        assert_eq!(water_rough(0.6, 0.04), DROP_ROUGH, "paint: the water's own gloss");
        assert!((water_rough(0.6, 0.5) - 0.6 * STRONG_KEEP).abs() < 1e-6, "chrome: most of its own");
        assert!(water_rough(0.6, 0.15) > DROP_ROUGH && water_rough(0.6, 0.15) < 0.6 * STRONG_KEEP, "between");
    }

    fn material(f: impl FnOnce(&mut NifMaterial)) -> NifMaterial {
        let mut m = NifMaterial { base: StandardMaterial::default(), extension: nvf_assets::nif_material::NifSurface::default() };
        m.base.emissive = LinearRgba::BLACK;
        f(&mut m);
        m
    }

    #[test]
    fn glass_glows_screens_and_blended_shapes_stay_dry() {
        let plain = material(|_| {});
        let w = GearPart::Weapon(A);
        assert_eq!(kind_for(w, Some("receiver:0"), None, &plain), Some(Kind::Weapon));
        assert_eq!(kind_for(GearPart::PipBoy, Some("pipboyarm:0"), None, &plain), Some(Kind::PipBoy));
        assert_eq!(kind_for(GearPart::PipBoy, None, Some(PipBoyPart::Button(nvf_play::pipboy::Page::Stats)), &plain), Some(Kind::PipBoy));
        assert_eq!(kind_for(GearPart::Skin, Some("arms:0"), None, &plain), Some(Kind::Skin));
        assert_eq!(kind_for(w, None, None, &material(|m| m.base.alpha_mode = AlphaMode::Mask(0.5))), Some(Kind::Weapon), "alpha-tested grates wet");
        for name in ["ScopeLens:0", "Glass", "reticle01", "CrossHair", "scopeview"] {
            assert_eq!(kind_for(w, Some(name), None, &plain), None, "{name}");
        }
        for part in [PipBoyPart::Screen, PipBoyPart::ScreenLit, PipBoyPart::Glare, PipBoyPart::Glow(nvf_play::pipboy::Page::Data), PipBoyPart::Needle] {
            assert_eq!(kind_for(GearPart::PipBoy, None, Some(part), &plain), None, "{part:?}");
        }
        for m in [
            material(|m| m.base.unlit = true),
            material(|m| m.base.alpha_mode = AlphaMode::Blend),
            material(|m| m.base.alpha_mode = AlphaMode::Add),
            material(|m| m.base.alpha_mode = AlphaMode::Premultiplied),
            material(|m| m.base.alpha_mode = AlphaMode::Multiply),
            material(|m| m.extension.refract = true),
            material(|m| m.extension.pipboy_screen = true),
            material(|m| m.extension.add_linear = true),
            material(|m| m.base.emissive = LinearRgba::rgb(1.0, 0.6, 0.2)),
        ] {
            assert_eq!(kind_for(w, None, None, &m), None, "{:?} {:?}", m.base.alpha_mode, m.base.emissive);
        }
        // A glow map: the shape is wet, its glowing texels are left dry in the shader.
        let mut mapped = material(|m| m.base.emissive = LinearRgba::rgb(1.0, 1.0, 1.0));
        mapped.base.emissive_texture = Some(Handle::default());
        assert_eq!(kind_for(w, None, None, &mapped), Some(Kind::Weapon));
        assert_eq!(arm_part("meshes\\pipboy3000\\pipboyarm.nif"), GearPart::PipBoy);
        assert_eq!(arm_part("meshes\\characters\\_male\\firstperson1stpersonarms.nif"), GearPart::Skin);
        assert_eq!([Kind::Weapon, Kind::PipBoy, Kind::Skin].map(Kind::tag), [0x4757_0001, 0x4757_0002, 0x4757_0003]);
    }

    #[test]
    fn the_film_darkens_porous_and_glosses_sealed_and_is_bounded() {
        for rough in [0.0, 0.1, 0.3, 0.5, 0.7, 0.9, 1.0] {
            for metallic in [0.0, 0.5, 1.0] {
                let (dark0, r0) = film(rough, metallic, 0.0);
                assert_eq!((dark0, r0), (1.0, rough), "dry is unchanged");
                let mut last = (1.0, rough);
                for w in [0.25, 0.5, 1.0] {
                    let (dark, r) = film(rough, metallic, w);
                    assert!(r <= rough && r >= rough.min(SEALED_ROUGH) - 1e-6, "never rougher, never a mirror: {rough} {metallic} {w}: {r}");
                    assert!((1.0 - DARKEN - 1e-6..=1.0).contains(&dark), "{dark}");
                    assert!(dark <= last.0 + 1e-6 && r <= last.1 + 1e-6, "more water, never less wet");
                    last = (dark, r);
                }
            }
        }
        // Painted wood or cloth darkens; polished metal does not, a matte metal goes glossy.
        assert!(film(0.9, 0.0, 1.0).0 < 0.7);
        assert_eq!(film(0.2, 1.0, 1.0).0, 1.0);
        assert!(film(0.6, 1.0, 1.0).1 < 0.4);
    }

    /// gear_wet.wesl's constants, the tag base and the clocks' wraps are the CPU's.
    #[test]
    fn the_shader_has_the_same_constants() {
        let source = include_str!("gear_wet.wesl");
        for (name, value) in [
            ("NVF_GEAR_DARKEN", DARKEN),
            ("NVF_GEAR_SEALED_ROUGH", SEALED_ROUGH),
            ("NVF_GEAR_POROUS_KEEP", POROUS_KEEP),
            ("NVF_GEAR_POROUS_FROM", POROUS_FROM),
            ("NVF_GEAR_POROUS_TO", POROUS_TO),
            ("NVF_GEAR_DROP_ROUGH", DROP_ROUGH),
            ("NVF_GEAR_DROP_WRAP", DROP_WRAP as f32),
            ("NVF_GEAR_STREAK_WRAP", STREAK_WRAP as f32),
        ] {
            assert!(source.contains(&format!("const {name}: f32 = {value:?};")), "{name}");
        }
        assert!(source.contains(&format!("const NVF_GEAR_TAG_BASE: u32 = 0x{TAG_BASE:08x}u;")));
        for (name, kind) in [("NVF_GEAR_WEAPON", Kind::Weapon), ("NVF_GEAR_PIPBOY", Kind::PipBoy), ("NVF_GEAR_SKIN", Kind::Skin)] {
            assert!(source.contains(&format!("const {name}: u32 = {}u;", kind as u32)), "{name}");
        }
        // Whole turns a wrap: the frequencies are whole numbers over the wrap.
        assert!(source.contains("let turns = f32(NVF_GEAR_DROP_TURNS + u32(h.w * f32(NVF_GEAR_DROP_TURNS_SPAN)));"));
        assert!(source.contains("let life = fract(clock * turns / NVF_GEAR_DROP_WRAP + k.x);"));
        // The running beads: the CPU twins below are these lines.
        use runs::*;
        for (name, value) in [
            ("NVF_GEAR_RUN_FROM", RUN_FROM),
            ("NVF_GEAR_RUN_SPREAD", RUN_SPREAD),
            ("NVF_GEAR_RUN_SHARE", RUN_SHARE),
            ("NVF_GEAR_RUN_COLUMN", RUN_COLUMN),
            ("NVF_GEAR_RUN_PERIOD", RUN_PERIOD),
            ("NVF_GEAR_RUN_RADIUS", RUN_RADIUS),
            ("NVF_GEAR_RUN_RADIUS_LARGE", RUN_RADIUS_LARGE),
            ("NVF_GEAR_RUN_STRETCH", RUN_STRETCH),
            ("NVF_GEAR_RUN_TRAIL", RUN_TRAIL),
            ("NVF_GEAR_RUN_TRAIL_WIDTH", RUN_TRAIL_WIDTH),
            ("NVF_GEAR_RUN_STEEP_FROM", RUN_STEEP_FROM),
            ("NVF_GEAR_RUN_FAST", RUN_FAST),
            ("NVF_GEAR_PX_FROM", PX_FROM),
            ("NVF_GEAR_PX_TO", PX_TO),
            ("NVF_GEAR_STRONG_FROM", STRONG_FROM),
            ("NVF_GEAR_STRONG_TO", STRONG_TO),
            ("NVF_GEAR_STRONG_KEEP", STRONG_KEEP),
        ] {
            assert!(source.contains(&format!("const {name}: f32 = {value:?};")), "{name}");
        }
        assert!(source.contains(&format!("const NVF_GEAR_RUN_TURNS: u32 = {RUN_TURNS}u;")));
        assert!(source.contains(&format!("const NVF_GEAR_RUN_TURNS_SPAN: u32 = {RUN_TURNS_SPAN}u;")));
        assert!(source.contains("let turns = f32(2u * (NVF_GEAR_RUN_TURNS + u32(h.z * f32(NVF_GEAR_RUN_TURNS_SPAN))));"), "even turns");
        assert!(source.contains("let speed = select(0.5, 1.0, steep >= NVF_GEAR_RUN_FAST);"));
        assert!(source.contains("let behind = fract(clock * turns * speed / NVF_GEAR_STREAK_WRAP - fall / NVF_GEAR_RUN_PERIOD + h.w) * NVF_GEAR_RUN_PERIOD;"));
        assert!(source.contains("let joins = NVF_GEAR_RUN_FROM + NVF_GEAR_RUN_SPREAD * k.y;"));
        assert!(source.contains("smoothstep(joins, joins + 0.08, amount)"));
        assert!(source.contains("let water_rough = mix(NVF_GEAR_DROP_ROUGH, max(NVF_GEAR_DROP_ROUGH, lit.rough * NVF_GEAR_STRONG_KEEP), strong);"));
        assert!(source.contains("wet.rough = min(wet.rough, mix(wet.rough, water_rough, water));"), "never rougher");
        // Down is the world's: the pattern's plane axes' world y.
        assert!(source.contains("let s = nvf_gear_runs(frame.q, vec2<f32>(-frame.t1.y, -frame.t2.y), drops, clocks.y, place.footprint);"));
        assert!(source.contains("return vec4<f32>(base * dark, min(rough, mix(rough, goal, w)));"), "never rougher");
        assert!(source.contains("let keep = 1.0 - smoothstep(NVF_GEAR_GLOW_FROM, NVF_GEAR_GLOW_TO, glow);"), "glowing texels stay");
        assert_eq!(nvf_assets::nif_material::GEAR_WET_DEF, "NVF_GEAR_WET");
        let material = include_str!("../../nvf-assets/src/nif_material.wesl");
        assert!(material.contains("if gear_kind != 0u && gear_lit_shape && gear_solid && max(gear_amounts.x, gear_amounts.y) > 0.0 {"), "dry or untagged: an early skip");
        assert!(material.find("let gear_out = nvf_gear_apply(").unwrap() < material.find("out.color = apply_pbr_lighting(pbr_input);").unwrap(), "before the lighting");
        assert!(material.contains("pbr_input.N, pbr_input.material.emissive.rgb, gear_f0, 0.0);"), "the dry F0 handed in, no water");
        assert!(material.contains("let gear_out = nvf_gear_apply(gear_kind, gear_amounts, globals.nvf_gear_clock, gear_in, gear_place);"), "the whole clock vector, the test view in w");
        assert!(
            material.contains("@if(NVF_PBR_REFLECT && ENVIRONMENT_MAP) if nvf_view_has_cube() { pbr_input.specular_occlusion = max(pbr_input.specular_occlusion, gear_out.water * reflect_share * reflect_occ); }"),
            "standing water reads the view's cube"
        );
        for (name, value) in [("NVF_GEAR_RIM_DARK", RIM_DARK), ("NVF_GEAR_CAP_GREY", CAP_GREY), ("NVF_GEAR_CAP_SHARE", CAP_SHARE)] {
            assert!(source.contains(&format!("const {name}: f32 = {value:?};")), "{name}");
        }
        for (name, view) in [("NVF_GEAR_VIEW_KIND", View::Kind), ("NVF_GEAR_VIEW_CELLS", View::Cells), ("NVF_GEAR_VIEW_WATER", View::Water)] {
            assert!(source.contains(&format!("const {name}: u32 = {}u;", view as u32)), "{name}");
        }
        assert!(source.contains("let test_view = u32(clamp(clocks.w, 0.0, 3.0) + 0.5);"));
        // Legacy "PBR" gives dry values only: its one line (the highlight's strength) comes first
        // and holds no weather.
        let legacy = material.find("@if(NVF_LEGACY_PBR) pbr_input.material.reflectance = ").expect("the legacy line");
        let line = material[legacy..].lines().next().expect("a line");
        for word in ["nvf_gear", "nvf_actor", "nvf_weather", "rain", "wet"] {
            assert!(!line.contains(word), "the legacy line reads {word}");
        }
        assert!(legacy < material.find("let gear_out = nvf_gear_apply(").unwrap());
        let globals = include_str!("../../vendor/bevy_render/src/globals.wesl");
        assert!(globals.contains("nvf_gear: vec4<f32>,\n    nvf_gear_clock: vec4<f32>,") || globals.contains("nvf_gear: vec4<f32>,\r\n    nvf_gear_clock: vec4<f32>,"));
    }

    /// The NIF shader's own source without the gear's lines: what it is without `NVF_GEAR_WET`.
    fn without_gear(source: &str) -> String {
        let mut out = String::new();
        let mut depth = 0i32;
        let braces = |l: &str| l.matches('{').count() as i32 - l.matches('}').count() as i32;
        for line in source.lines() {
            if depth > 0 {
                depth += braces(line);
                continue;
            }
            if line.trim_start().starts_with("@if(NVF_GEAR_WET") {
                depth = braces(line).max(0);
                continue;
            }
            out.push_str(line);
            out.push('\n');
        }
        out
    }

    /// nif_material.wesl composes and validates with the gear's def (bindless or not, with texture
    /// coordinates or without, the Pip-Boy's screen or another shape), and without it is
    /// declaration for declaration the shader with the gear's lines taken out, first person or
    /// not: nothing else is drawn differently, the screen's picture included.
    #[test]
    fn the_nif_shader_composes_with_the_gear_and_is_unchanged_without_it() {
        use crate::mesh_blend_shader_tests::{compose, declaration_difference, declarations, nif_defs, sources, vendored_modules};
        use nvf_assets::nif_surface_blend::HeightLayout;
        let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut modules = vendored_modules();
        let root = manifest.join("../nvf-assets/src");
        sources(&root, "nvf_assets", &root, &mut modules);
        modules.push(("embedded://nvforever/terrain_weights.wesl".into(), include_str!("terrain_weights.wesl").into()));
        modules.push(("embedded://nvforever/gear_wet.wesl".into(), include_str!("gear_wet.wesl").into()));
        let entry = "embedded://nvf_assets/nif_material.wesl";
        let original = modules.iter().find(|(p, _)| p == entry).map(|(_, s)| s.clone()).expect("nif_material.wesl");
        let stripped = without_gear(&original);
        assert_ne!(stripped, original);
        let mut before = modules.clone();
        before.iter_mut().find(|(p, _)| p == entry).unwrap().1 = stripped;
        for bindless in [false, true] {
            for uvs in [true, false] {
                for (first_person, screen) in [(false, false), (true, false), (false, true), (true, true)] {
                    let mut base = nif_defs(bindless, false, false, false, HeightLayout::STORED);
                    if !uvs {
                        base.retain(|d| *d != ShaderDefVal::from("VERTEX_UVS_A"));
                    }
                    if first_person {
                        base.push("FIRST_PERSON_DEPTH".into());
                    }
                    // The Pip-Boy's screen (nif_material.rs gives its main pass the def): its
                    // glass's drops are the gear's lines too.
                    if screen {
                        base.push("PIPBOY_SCREEN".into());
                    }
                    let key = format!("bindless={bindless} uvs={uvs} first_person={first_person} screen={screen}");
                    let off = declarations(&compose(&modules, entry, &base));
                    if let Some(d) = declaration_difference(&off, &declarations(&compose(&before, entry, &base))) {
                        panic!("{key}: without the def the shader is not the one without the gear; {d}");
                    }
                    if first_person {
                        let mut defs = base.clone();
                        defs.push(nvf_assets::nif_material::GEAR_WET_DEF.into());
                        let on = compose(&modules, entry, &defs);
                        assert!(declaration_difference(&declarations(&on), &off).is_some(), "{key}: the def changes the shader");
                    }
                }
            }
        }
    }
}
