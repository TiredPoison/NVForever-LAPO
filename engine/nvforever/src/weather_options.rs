//! The Advanced weather rows' own choices [design: NVForever's own, nothing of the original's]:
//! what the rows under Graphics > Advanced Weather keep beside the two `graphics.rs` holds
//! (`advanced-weather` itself and `actor-droplets`). Each is one value the whole process reads,
//! as `wind_field::advanced` is: the consumers are systems and shader uniforms' writers all over
//! the crate, several of them outside any `World` borrow.
//!
//! A choice answers only while Advanced weather is on ([`crate::wind_field::advanced`], latched
//! at the start of a frame): off, every reader gets the answer that draws and sounds as there
//! was no Advanced weather at all. The rows themselves ([`row`], [`audio_volume_row`]) show what
//! is stored, whatever the parent says, so a choice made while the parent is off is kept.
//!
//! The rows are registered in settings.rs (`register_weather_rows`), placed and greyed by
//! `nvf_settings_layout` (`SECTIONS`, `NEEDS`), and listed in docs/settings-reference.md.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// A switch row of the Advanced weather category.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// Runs of water down people and creatures' steep faces, on every kind of outfit
    /// (actor_wet.wesl; without it only where much water stands, as before the row).
    ActorStreams,
    /// Drops and runs on the Pip-Boy's screen glass, bending the picture under them
    /// (gear_wet.wesl `nvf_gear_screen`).
    PipboyDroplets,
    /// A lightning flash lights its cloud from inside and from behind (cloud_flash.wesl).
    CloudLightning,
    /// Shots, blasts, swings and creatures on the move stir the air about them (local_wind.rs).
    LocalWind,
    /// Mist, dust, splashes and insects placed by the ground about the player
    /// (ground_probe.rs, ground_fx.rs).
    GroundEffects,
    /// The ground mist and dust in the air scatter the light more than once: thicker, softer,
    /// lit from within toward the sun (ground_dust.wesl, medium_air_local.wesl).
    FogScatter,
    /// Blended particle systems hide each other by depth, whatever order they are drawn in
    /// (particle_moments.rs). The one row that starts off under Advanced weather: it changes how
    /// every blended particle is drawn.
    ParticleDepth,
}

impl Choice {
    #[cfg_attr(not(test), allow(dead_code))]
    pub const ALL: [Choice; 7] = [Choice::ActorStreams, Choice::PipboyDroplets, Choice::CloudLightning, Choice::LocalWind, Choice::GroundEffects, Choice::FogScatter, Choice::ParticleDepth];

    /// The row's key (the INI's and the test aid's).
    pub const fn key(self) -> &'static str {
        match self {
            Choice::ActorStreams => "actor-streams",
            Choice::PipboyDroplets => "pipboy-droplets",
            Choice::CloudLightning => "cloud-lightning",
            Choice::LocalWind => "local-wind",
            Choice::GroundEffects => "ground-effects",
            Choice::FogScatter => "fog-scatter",
            Choice::ParticleDepth => "particle-depth",
        }
    }

    fn cell(self) -> &'static AtomicBool {
        // On once Advanced weather is: the parent row is the one switch a player has to find.
        // But Particle depth blending, which is off until asked for.
        static CELLS: [AtomicBool; 7] = [AtomicBool::new(true), AtomicBool::new(true), AtomicBool::new(true), AtomicBool::new(true), AtomicBool::new(true), AtomicBool::new(true), AtomicBool::new(false)];
        &CELLS[self as usize]
    }
}

/// What the row stores, whatever Advanced weather says (the settings page's `get`).
pub fn row(choice: Choice) -> bool {
    choice.cell().load(Ordering::Relaxed)
}

/// Store the row (the settings page's `set`; the INI at the start). It applies at once: every
/// reader asks each frame.
pub fn set_row(choice: Choice, on: bool) {
    choice.cell().store(on, Ordering::Relaxed);
}

/// Whether the choice draws now: its row on and Advanced weather on.
pub fn on(choice: Choice) -> bool {
    crate::wind_field::advanced() && row(choice)
}

/// The row's key of the weather's volume slider.
pub const AUDIO_VOLUME_KEY: &str = "weather-audio-volume";

/// The slider's steps: 5 % each, 0 to 100 %.
pub const AUDIO_VOLUME_STEP: f32 = 0.05;

/// The stored volume's bits (an `f32` in 0..=1; full at the start).
static AUDIO_VOLUME: AtomicU32 = AtomicU32::new(0x3f80_0000);

/// What the slider stores (0..=1), whatever Advanced weather says.
pub fn audio_volume_row() -> f32 {
    f32::from_bits(AUDIO_VOLUME.load(Ordering::Relaxed))
}

/// Store the slider: held to 0..=1, a value not a number counting as full.
pub fn set_audio_volume(part: f32) {
    let part = if part.is_finite() { part.clamp(0.0, 1.0) } else { 1.0 };
    AUDIO_VOLUME.store(part.to_bits(), Ordering::Relaxed);
}

/// The share of their own loudness the weather's sounds play at now (rain, wind and thunder:
/// weather_audio.rs, weather_fx.rs): the slider's with Advanced weather on, 1 exactly with it
/// off, so the sounds are then what they were before the row.
pub fn audio_volume() -> f32 {
    volume_for(crate::wind_field::advanced(), audio_volume_row())
}

/// [`audio_volume`]'s rule, apart from the process's state.
pub fn volume_for(advanced: bool, stored: f32) -> f32 {
    if advanced && stored.is_finite() {
        stored.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_choice_has_its_own_key_and_cell() {
        let keys: std::collections::BTreeSet<&str> = Choice::ALL.iter().map(|c| c.key()).collect();
        assert_eq!(keys.len(), Choice::ALL.len());
        for (i, c) in Choice::ALL.into_iter().enumerate() {
            assert_eq!(c as usize, i, "{c:?}: `cell` indexes by the variant");
        }
    }

    #[test]
    fn the_volume_is_full_without_advanced_weather() {
        assert_eq!(volume_for(false, 0.0), 1.0);
        assert_eq!(volume_for(false, 0.35), 1.0);
        assert_eq!(volume_for(true, 0.35), 0.35);
        assert_eq!(volume_for(true, 0.0), 0.0);
        assert_eq!(volume_for(true, 7.0), 1.0);
        assert_eq!(volume_for(true, f32::NAN), 1.0);
    }
}
