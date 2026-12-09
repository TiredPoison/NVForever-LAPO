//! Which NVR settings an area's look is read from: NVR's own settings file and the presets
//! Cartographer stacks for the place, read through the load order and layered as
//! docs/spec-notes/area-looks.md §7 describes (from Cartographer's own preset rules and
//! nvr-compat.md §2). Nothing here draws anything; [`follow_place`] hands the result to
//! [`AreaLook`](super::AreaLook) whenever the place changes.

use bevy::prelude::*;
use nvf_assets::GameData;
use std::collections::HashMap;

/// NVR's settings file, under Data [observed: Hikikomori NVR's copy].
pub const NVR_SETTINGS: &str = "nvse\\plugins\\NewVegasReloaded.dll.toml";
/// Cartographer's map of presets per place [observed].
pub const CARTOGRAPHER_MAP: &str = "config\\Cartographer\\NVR.ini";
/// The folder of Cartographer's NVR presets, one `<name>.ini` each [observed].
const PRESET_FOLDER: &str = "config\\Cartographer\\NVRPresets";

/// A section's name as it is compared: no leading `_`, any case (§7 "Settings text").
fn section_name(raw: &str) -> String {
    raw.trim().trim_start_matches('_').to_ascii_lowercase()
}

/// A setting's value: a number, `true`/`false` as 1/0, quotes dropped; `None` for anything
/// else (the key is still named).
fn number_of(raw: &str) -> Option<f32> {
    let v = raw.trim().trim_matches('"').trim();
    if v.eq_ignore_ascii_case("true") {
        Some(1.0)
    } else if v.eq_ignore_ascii_case("false") {
        Some(0.0)
    } else {
        v.parse::<f32>().ok()
    }
}

/// The settings of one file, or of a stack of files laid over each other: for each section
/// and key a file names, its number (or `None` when the value is not one).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    named: HashMap<(String, String), Option<f32>>,
}

impl Settings {
    /// The settings of NVR's TOML or of a preset (the same form, §7).
    pub fn parse(text: &str) -> Settings {
        let mut named = HashMap::new();
        let mut section: Option<String> = None;
        for raw in text.trim_start_matches('\u{feff}').lines() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            if line.starts_with('[') {
                section = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')).map(section_name);
                continue;
            }
            let (Some(open), Some((key, value))) = (&section, line.split_once('=')) else { continue };
            let key = key.trim().to_ascii_lowercase();
            if key.is_empty() {
                continue;
            }
            // A key given twice in one file: the first one counts [design].
            named.entry((open.clone(), key)).or_insert_with(|| number_of(value));
        }
        Settings { named }
    }

    /// The number set for `key` in `section` (`_` before the section's name or not, any case).
    pub fn get(&self, section: &str, key: &str) -> Option<f32> {
        self.named.get(&(section_name(section), key.trim().to_ascii_lowercase())).copied().flatten()
    }

    /// How many settings it names.
    fn count(&self) -> usize {
        self.named.len()
    }

    /// `upper` laid over these: every setting `upper` names replaces this one's.
    fn cover_with(&mut self, upper: &Settings) {
        for (at, value) in &upper.named {
            self.named.insert(at.clone(), *value);
        }
    }

    /// Only the settings whose section and key `default` also names (the key rule, §7).
    fn kept_by(&self, default: &Settings) -> Settings {
        Settings { named: self.named.iter().filter(|(at, _)| default.named.contains_key(*at)).map(|(at, v)| (at.clone(), *v)).collect() }
    }
}

/// Cartographer's map (`NVR.ini`): the default presets and the override lines.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Map {
    exterior: Option<String>,
    interior: Option<String>,
    /// Lower-cased EditorID to the line's preset names, in the line's order.
    overrides: HashMap<String, Vec<String>>,
}

impl Map {
    pub fn parse(text: &str) -> Map {
        let mut map = Map::default();
        let mut section = String::new();
        for raw in text.trim_start_matches('\u{feff}').lines() {
            let line = raw.split(';').next().unwrap_or("").trim();
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                section = name.trim().to_ascii_lowercase();
                continue;
            }
            let Some((key, value)) = line.split_once('=') else { continue };
            let (key, names) = (key.trim(), value.split(',').map(str::trim).filter(|n| !n.is_empty()).map(String::from).collect::<Vec<_>>());
            match section.as_str() {
                "main" if key.eq_ignore_ascii_case("Exterior") => map.exterior = names.into_iter().next(),
                "main" if key.eq_ignore_ascii_case("Interior") => map.interior = names.into_iter().next(),
                // An EditorID given twice: the later line counts [design].
                "overrides" if !key.is_empty() => {
                    map.overrides.insert(key.to_ascii_lowercase(), names);
                }
                _ => {}
            }
        }
        map
    }

    /// The default preset outdoors or indoors.
    pub fn default_preset(&self, interior: bool) -> Option<&str> {
        if interior { self.interior.as_deref() } else { self.exterior.as_deref() }
    }

    /// The preset names stacked for `place`, lowest first: the default, then the place's
    /// override line in order; a name given twice is kept at its highest place.
    pub fn presets_for(&self, place: &Place) -> Vec<String> {
        let line = place.editor_id().and_then(|id| self.overrides.get(&id.to_ascii_lowercase()));
        let mut names: Vec<String> = Vec::new();
        for name in self.default_preset(place.interior).map(String::from).into_iter().chain(line.into_iter().flatten().cloned()) {
            names.retain(|n| !n.eq_ignore_ascii_case(&name));
            names.push(name);
        }
        names
    }
}

/// Where the camera is, as far as the presets go.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Place {
    /// The current worldspace's EditorID.
    pub world: Option<String>,
    /// The interior cell's EditorID.
    pub cell: Option<String>,
    pub interior: bool,
}

impl Place {
    /// The EditorID the override line is looked up by: the cell's indoors, the worldspace's
    /// outdoors (an interior never takes its worldspace's line).
    fn editor_id(&self) -> Option<&str> {
        if self.interior { self.cell.as_deref() } else { self.world.as_deref() }
    }

    fn describe(&self) -> String {
        if self.interior {
            format!("interior {}", self.cell.as_deref().unwrap_or("?"))
        } else {
            format!("worldspace {}", self.world.as_deref().unwrap_or("?"))
        }
    }
}

/// What the look of a place is read from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stacks {
    /// The place's settings: NVR's file, the default preset, the override line's presets.
    pub place: Settings,
    /// NVR's file under the default preset alone (what the light balance is compared with).
    pub reference: Settings,
    /// The presets found and stacked, lowest first.
    pub presets: Vec<String>,
    /// How many files went into `place` (NVR's own counted).
    pub layers: usize,
}

/// The stacks for `place`. `base` is NVR's own settings file, `preset` gives a preset's
/// settings by name (`None` when its file is not in the load order).
pub fn stacks_for(base: Option<&Settings>, map: &Map, place: &Place, mut preset: impl FnMut(&str) -> Option<Settings>) -> Stacks {
    let default_name = map.default_preset(place.interior);
    let default = default_name.and_then(&mut preset);
    let mut reference = base.cloned().unwrap_or_default();
    if let Some(d) = &default {
        reference.cover_with(d);
    }
    let mut out = Stacks { place: base.cloned().unwrap_or_default(), reference, presets: Vec::new(), layers: usize::from(base.is_some()) };
    for name in map.presets_for(place) {
        let is_default = default_name.is_some_and(|d| d.eq_ignore_ascii_case(&name));
        let Some(settings) = (if is_default { default.clone() } else { preset(name.as_str()) }) else { continue };
        // Above the default only what the default's file names; without that file, all.
        let settings = match (&default, is_default) {
            (Some(d), false) => settings.kept_by(d),
            _ => settings,
        };
        out.place.cover_with(&settings);
        out.presets.push(name);
        out.layers += 1;
    }
    out
}

/// The files read once the game's data is up, and the presets read so far.
#[derive(Resource, Default)]
pub struct PresetFiles {
    base: Option<Settings>,
    map: Option<Map>,
    /// Lower-cased preset name to its settings, `None` when it has no file.
    read: HashMap<String, Option<Settings>>,
}

impl PresetFiles {
    fn preset(&mut self, data: &GameData, name: &str) -> Option<Settings> {
        self.read.entry(name.to_ascii_lowercase()).or_insert_with(|| read_text(data, &format!("{PRESET_FOLDER}\\{name}.ini")).map(|t| Settings::parse(&t))).clone()
    }
}

fn read_text(data: &GameData, path: &str) -> Option<String> {
    data.read(path).map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// Read NVR's settings file and Cartographer's map once the game's data is there.
pub(super) fn load(mut commands: Commands, data: Option<Res<GameData>>, files: Option<Res<PresetFiles>>) {
    let (None, Some(data)) = (files, data) else { return };
    let base = read_text(&data, NVR_SETTINGS).map(|t| Settings::parse(&t));
    let map = read_text(&data, CARTOGRAPHER_MAP).map(|t| Map::parse(&t));
    match (&base, &map) {
        (None, None) => info!("area look: no {NVR_SETTINGS} and no {CARTOGRAPHER_MAP} in the load order; the engine's own look"),
        _ => info!(
            "area look: {} ({} settings); {}",
            if base.is_some() { NVR_SETTINGS } else { "no NVR settings file" },
            base.as_ref().map_or(0, Settings::count),
            if map.is_some() { format!("Cartographer's {CARTOGRAPHER_MAP} picks the presets per worldspace and interior cell") } else { "no Cartographer map".to_string() }
        ),
    }
    commands.insert_resource(PresetFiles { base, map, read: HashMap::new() });
}

/// The place the camera is in.
fn place_now(world: Option<&crate::world::WorldData>, sky: Option<&crate::sky::SkyState>, streamer: Option<&crate::world::Streamer>) -> Place {
    let cell = streamer.and_then(|s| s.interior);
    Place {
        world: world.and_then(|w| w.index.worldspaces.get(&w.world)).and_then(|ws| ws.edid.clone()),
        cell: world.zip(cell).and_then(|(w, c)| w.index.cells.get(&c)).and_then(|c| c.edid.clone()),
        interior: cell.is_some() || sky.is_some_and(|s| s.interior.is_some()),
    }
}

/// On a change of place, stack the place's presets and give the area look its new mood.
pub(super) fn follow_place(
    data: Option<Res<GameData>>,
    files: Option<ResMut<PresetFiles>>,
    world: Option<Res<crate::world::WorldData>>,
    sky: Option<Res<crate::sky::SkyState>>,
    streamer: Option<Res<crate::world::Streamer>>,
    look: Option<ResMut<super::AreaLook>>,
    mut last: Local<Option<Place>>,
) {
    let (Some(data), Some(mut files), Some(mut look)) = (data, files, look) else { return };
    if files.base.is_none() && files.map.is_none() {
        return;
    }
    let place = place_now(world.as_deref(), sky.as_deref(), streamer.as_deref());
    if last.as_ref() == Some(&place) {
        return;
    }
    *last = Some(place.clone());
    let map = files.map.clone().unwrap_or_default();
    let base = files.base.clone();
    let stacks = stacks_for(base.as_ref(), &map, &place, |name| files.preset(&data, name));
    if stacks.layers == 0 {
        info!("area look: {}: no NVR settings or preset files; the engine's own look", place.describe());
        look.target = None;
        return;
    }
    let mood = super::Mood::parse(&stacks.place, &stacks.reference);
    let from = if stacks.presets.is_empty() { "NVR's settings alone".to_string() } else { format!("presets {}", stacks.presets.join(" < ")) };
    let missing: Vec<String> = map.presets_for(&place).into_iter().filter(|n| !stacks.presets.iter().any(|p| p.eq_ignore_ascii_case(n))).collect();
    if !missing.is_empty() {
        debug!("area look: presets not in the load order, passed over: {}", missing.join(", "));
    }
    info!("area look: {} uses {from} (strength {:.2}): {}", place.describe(), look.strength, mood.describe());
    look.target = Some(mood);
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOML: &str = "# NVR's own\n[_Shaders.Tonemapping.Main]\nExposure = 2.0 # a comment\nGamma = 1.2\nSaturation = 1.0\n\
[_Shaders.Tonemapping.Status]\nEnabled = true\n[_Shaders.PBR.Main]\nAmbientScale = 1.0\n";
    const DEFAULT: &str = "[Shaders.Tonemapping.Main]\nExposure=3.0\nGamma=1.3\n[Shaders.PBR.Main]\nAmbientScale=1.75\n";
    const MAP: &str = "; Cartographer\n[Main]\nExterior=Default\nInterior=Indoors\n\n[Overrides]\nWastelandNV=Default,NoPBR,Performance\n\
;TTW\nWasteland = DCWorld, NoPBR ,Performance\nDLC01PittWorld=ThePitt,NoPBR\nDLC05Bridge=Zeta\nGSDocMitchellHouse=BloomTeriors\nTwice=A,Default\n";

    fn outdoors(world: &str) -> Place {
        Place { world: Some(world.into()), cell: None, interior: false }
    }

    fn indoors(world: &str, cell: Option<&str>) -> Place {
        Place { world: Some(world.into()), cell: cell.map(String::from), interior: true }
    }

    #[test]
    fn settings_text_reads_numbers_booleans_comments_and_both_section_spellings() {
        let s = Settings::parse("\u{feff}[_Shaders.Tonemapping.Main]\nExposure = 2.5 # day\nName = \"words\"\n[Shaders.Tonemapping.Status]\nEnabled=true\nlonely line\n=3\n");
        assert_eq!(s.get("Shaders.Tonemapping.Main", "exposure"), Some(2.5));
        assert_eq!(s.get("_shaders.tonemapping.main", "Exposure"), Some(2.5), "a leading _ and the case do not matter");
        assert_eq!(s.get("Shaders.Tonemapping.Status", "Enabled"), Some(1.0));
        assert_eq!(s.get("Shaders.Tonemapping.Main", "Name"), None, "named, but not a number");
        assert_eq!(s.count(), 3);
        assert_eq!(Settings::parse("Exposure=1\n").count(), 0, "a key before any section belongs to none");
        let twice = Settings::parse("[A]\nk=1\nk=2\n");
        assert_eq!(twice.get("A", "k"), Some(1.0), "the first of a key given twice counts");
        assert_eq!(Settings::parse("[A]\nk=\"0.5\"\nb=False\n").get("A", "k"), Some(0.5));
        assert_eq!(Settings::parse("[A]\nb=False\n").get("A", "b"), Some(0.0));
    }

    #[test]
    fn the_map_gives_the_defaults_and_the_override_lines() {
        let map = Map::parse(MAP);
        assert_eq!((map.default_preset(false), map.default_preset(true)), (Some("Default"), Some("Indoors")));
        let names = |p: &Place| map.presets_for(p).join(",");
        assert_eq!(names(&outdoors("wasteland")), "Default,DCWorld,NoPBR,Performance", "every name of the line, spaces dropped, any case");
        assert_eq!(names(&outdoors("DLC01PittWorld")), "Default,ThePitt,NoPBR");
        assert_eq!(names(&outdoors("SomewhereElse")), "Default");
        assert_eq!(names(&outdoors("WastelandNV")), "Default,NoPBR,Performance", "the default named again is read once");
        assert_eq!(names(&outdoors("Twice")), "A,Default", "a name given twice stands at its highest place");
        // An interior goes by its cell, never by its worldspace's line.
        assert_eq!(names(&indoors("Wasteland", Some("dlc05bridge"))), "Indoors,Zeta");
        assert_eq!(names(&indoors("Wasteland", Some("MegatonHouse"))), "Indoors");
        assert_eq!(names(&indoors("Wasteland", None)), "Indoors");
        assert_eq!(names(&Place::default()), "Default", "no EditorID: the default alone");
        assert!(Map::parse("").presets_for(&outdoors("Wasteland")).is_empty());
        let later = Map::parse("[Overrides]\nX=A\nX=B\n");
        assert_eq!(later.presets_for(&outdoors("X")), vec!["B".to_string()], "the later line of an EditorID counts");
    }

    fn files(name: &str) -> Option<Settings> {
        let text = match name {
            "Default" => DEFAULT,
            "Indoors" => "[Shaders.Tonemapping.Interiors]\nExposure=2.75\n",
            // Partial, with a key and a section the default does not name.
            "DCWorld" => "[Shaders.Tonemapping.Main]\nExposure=2.6\nHighlightSaturation=2\n[Shaders.Rain.Main]\nAmount=1\n",
            "Performance" => "[Shaders.PBR.Main]\nAmbientScale=0.8\n",
            "Zeta" => "[Shaders.Tonemapping.Interiors]\nExposure=1.5\n",
            _ => return None,
        };
        Some(Settings::parse(text))
    }

    #[test]
    fn the_stack_lays_presets_over_nvrs_file_in_order_and_passes_over_missing_ones() {
        let (base, map) = (Settings::parse(TOML), Map::parse(MAP));
        let s = stacks_for(Some(&base), &map, &outdoors("Wasteland"), files);
        assert_eq!(s.presets, ["Default", "DCWorld", "Performance"], "NoPBR has no file and is passed over");
        assert_eq!(s.layers, 4);
        assert_eq!(s.place.get("Shaders.Tonemapping.Main", "Exposure"), Some(2.6), "the highest layer that names it");
        assert_eq!(s.place.get("Shaders.Tonemapping.Main", "Gamma"), Some(1.3), "the default's, which DCWorld leaves out");
        assert_eq!(s.place.get("Shaders.Tonemapping.Main", "Saturation"), Some(1.0), "NVR's file, which no preset names");
        assert_eq!(s.place.get("Shaders.PBR.Main", "AmbientScale"), Some(0.8));
        assert_eq!(s.reference.get("Shaders.PBR.Main", "AmbientScale"), Some(1.75), "the reference is NVR's file under the default alone");
        assert_eq!(s.reference.get("Shaders.Tonemapping.Main", "Exposure"), Some(3.0));
    }

    #[test]
    fn a_preset_above_the_default_sets_only_what_the_default_names() {
        let s = stacks_for(None, &Map::parse(MAP), &outdoors("Wasteland"), files);
        assert_eq!(s.place.get("Shaders.Tonemapping.Main", "HighlightSaturation"), None);
        assert_eq!(s.place.get("Shaders.Rain.Main", "Amount"), None);
        // Without the default's file nothing is filtered.
        let no_default = stacks_for(None, &Map::parse(MAP), &outdoors("Wasteland"), |n| if n == "Default" { None } else { files(n) });
        assert_eq!(no_default.place.get("Shaders.Rain.Main", "Amount"), Some(1.0));
        assert_eq!(no_default.presets, ["DCWorld", "Performance"]);
        assert_eq!(no_default.reference, Settings::default());
    }

    #[test]
    fn an_interior_cell_takes_its_own_line_over_the_interior_default() {
        let indoors_map = Map::parse(MAP);
        let zeta = stacks_for(None, &indoors_map, &indoors("Wasteland", Some("DLC05Bridge")), files);
        assert_eq!(zeta.presets, ["Indoors", "Zeta"]);
        assert_eq!(zeta.place.get("Shaders.Tonemapping.Interiors", "Exposure"), Some(1.5));
        let house = stacks_for(None, &indoors_map, &indoors("Wasteland", Some("GSDocMitchellHouse")), files);
        assert_eq!(house.presets, ["Indoors"], "BloomTeriors has no file");
    }

    #[test]
    fn nvrs_file_alone_or_nothing_at_all() {
        let base = Settings::parse(TOML);
        let alone = stacks_for(Some(&base), &Map::default(), &outdoors("Wasteland"), files);
        assert_eq!((alone.layers, alone.presets.len()), (1, 0));
        assert_eq!(alone.place, alone.reference, "NVR without Cartographer is its own reference");
        let nothing = stacks_for(None, &Map::default(), &outdoors("Wasteland"), files);
        assert_eq!(nothing.layers, 0);
        assert_eq!(nothing.place, Settings::default());
    }

    #[test]
    fn a_stack_feeds_the_mood() {
        let base = Settings::parse(&format!("{TOML}[_Shaders.PBR.Status]\nEnabled = true\n[_Shaders.Tonemapping.Main]\nTonemappingMode = 10\n"));
        let s = stacks_for(Some(&base), &Map::parse(MAP), &outdoors("Wasteland"), files);
        let mood = super::super::Mood::parse_with(&s.place, &s.reference, [1.0; 3]);
        // TonemappingMode is a second [_Shaders.Tonemapping.Main] section's key: still read.
        assert_eq!(mood.profiles[0].tone, 0.0, "Linearization and the shoulder's keys are missing: no tone step");
        // Performance's AmbientScale 0.8 against the default's 1.75: less ambient light, held to the range.
        assert_eq!(mood.profiles[0].ambient, super::super::LIGHT_RANGE.0);
        assert_eq!(mood.profiles[0].direct, 1.0, "no LightingScale anywhere: the engine's own");
    }
}
