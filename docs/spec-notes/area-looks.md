# Area looks: the mood of an NVR preset, per place

What this note covers: how the engine reads the New Vegas Reloaded (NVR) settings that a
modlist ships, which of them Cartographer stacks for a place, and what the engine makes of
them. Code: `engine/nvforever/src/area_look/presets.rs` (which files, which preset for which
place, how they stack: §7), `engine/nvforever/src/area_look.rs` (the mood), `imagespace.wesl`
(the grade), `sky.rs` (`SkyState::set_area_lights`).

The area look stands alone: it needs no other NVR effect of the engine. NVR's bloom,
sharpening, height fog, Cinema, Water Lens, Bloom Legacy, rain on the lens and Wet World are
not part of it and are not drawn by this feature (§3).

Sources, and nothing else: the settings files of the load order (names and numbers), the
comments in NVR's shipped defaults file, and Cartographer's own text file on how presets
stack. NVR's source code and shader files are not opened, here or on the web. The game's
picture with NVR running was not measured for this note either (whether it may be is the
project owner's call, not made yet), so every formula in §4 is ours and tagged so.

## 1. The files

- `nvse\plugins\NewVegasReloaded.dll.toml`: NVR's settings, sections named
  `[_Shaders.<Effect>.<Part>]`, lines `key = number|true|false`, `#` comments [observed:
  Hikikomori NVR's copy].
- `config\Cartographer\NVR.ini`: which presets a place takes. `[Main]` has `Exterior=<preset>`
  and `Interior=<preset>`; `[Overrides]` has lines `<EditorID>=<preset>[,<preset>…]`, `;`
  comments [observed: Hikikomori NVR's copy: `Wasteland=DCWorld,NoPBR,Performance`,
  `DLC01PittWorld=ThePitt,NoPBR`, forty `DLC05…` interior cells `=Zeta`].
- `config\Cartographer\NVRPresets\<preset>.ini`: a preset, the same keys as the TOML with the
  sections named without the leading `_` [observed].
- Most effects have three parts: `Main` (day), `Night`, `Interiors` [observed: the section
  names; "Main" as day and a blend by the sun's height is [hypothesis]].

## 2. How presets stack

[documented: Cartographer's `config\Cartographer\NVRPresets\_preset.txt`] The priority is
"Default < keyword-alias presets < keyword presets < override presets". An override line is
`<cell or worldspace EditorID>=<preset1>[,<preset2>,...]`. A preset other than the default
may hold only some of the settings.

What the engine does with that:

- The stack for a place, lowest first: NVR's own TOML, the `[Main]` preset (Exterior
  outdoors, Interior indoors), then the override line's presets in the order listed
  [hypothesis: a later name on a line lies over an earlier one; the text file does not say].
- An exterior is looked up by its worldspace's EditorID, an interior by its cell's EditorID.
  An interior never takes the override of the worldspace the player came from [hypothesis:
  an interior cell belongs to no worldspace in the data].
- A key is taken from the highest layer that has it; a section or key a layer leaves out
  comes from the layer below. A preset above the default one sets only the keys the default
  preset's file also names [documented: Cartographer's scripts, read for behaviour with the
  owner's leave, `nvr-compat.md` §2].
- A preset named in the map whose file is not in the load order is passed over and the rest
  of the stack still counts [observed: Hikikomori NVR's map names `NoPBR`, `BloomTeriors` and
  `Performance` and ships none of those files; `Performance` comes with separate tier mods].

## 3. Not taken over

- Keyword presets (`Settings.ini` `[Keywords]`, e.g. `DCMetro = DCMetro` [observed]): which
  records carry a keyword is not in these files [unknown], so they are skipped.
- NVR's other effects named in the same files: Bloom, Bloom Legacy, Sharpening, Volumetric
  Fog, Cinema, Water Lens, Precipitations, Wet World [observed: the TOML's sections]. Their
  values are read along with the rest (they are lines of the same files) but nothing in the
  area look uses them [design: out of the feature's scope].
- NVR's tonemapping operator (`TonemappingMode`) and `Exposure`: see §5.
- Shadows, PBR material values, ambient occlusion, water, sky scattering, terrain: the engine
  has its own of each; the presets' numbers for them belong to NVR's implementations.

## 4. The mood (all of it [hypothesis] or [engineering choice], tuned by eye)

Superseded: the grade is now NVR's own tone and Image Adjust steps, described in `nvr-compat.md`. What follows is the first, guessed grade, kept for its history.

Per part (day, night, interiors) the stack gives one mood: two tints, a contrast, a
saturation, a tone power, and three light factors.

**Split-tone tint, from Image Adjust** (`Strength` S, `Brightness` B, `DarkColorR/G/B`,
`LightColorR/G/B`, `Contrast`, `Saturation`) [hypothesis: Strength mixes an adjusted picture
into the plain one, and the adjusted picture is the plain one times Brightness times the
colour of its tone range]. So a tone range's gain per channel is `(1 − S) + S·B·colour`.
Checked only for making sense of the numbers: Hikikomori's default day preset (S 0.1, B 13.5,
dark 0.2/0.275/−0.275, light 0.3/0.45/0.6) gives gains near 1 to 1.7, not near 0 or 10
[observed: the values; the reading stays a hypothesis].

The cast of a tone range is how far each channel's gain stands from the gain of the colour's
own lightness, `d = S·B·(colour − lightness of the colour)`, bounded: a channel becomes
`1 + reach·tanh(0.6·d ÷ reach)`, reach 0.3 outdoors and 0.1 indoors, and the three are then
divided by their lightness so the range is made neither brighter nor darker; each channel is
held to 0.6..1.5 [engineering choice]. The bound is there because many colours have values
under 0 where `S·B` is large: Freeside's light tones are −0.4/−0.475/0.0001 and most
interiors' 0.45/−0.25/0.2 at 0.3 × 15 [observed: the values]. Dividing the gains by their
lightness (the first version) made those hard magenta (red 1.5, green 0.6) [observed: the
log's values; reported in play]. Indoors the cast is a hint of colour only: the numbers are
the largest there and their meaning the least sure. Contrast and saturation are
`1 + S·(value − 1)`.

How bright the light tones are left beside the dark ones (the light gain's lightness over
the dark gain's), and the contrast, are compared with the default preset's like the values
below: the square root of the ratio, the balance held to 0.7..1.4 and the contrast to
0.85..1.25; the light tones are multiplied by the square root of that balance and the dark
ones divided by it. Taken as they are (the first version), the default preset's own balance
and contrast darkened the Mojave's ground, whitened its pale hills and far terrain and made
sunlit highlights harsh [observed: captures at Goodsprings with the look on and off]; now
the default area gets the cast alone.

**Compared with the default preset.** The values below depend on NVR's own lighting, so the
engine takes each as a ratio to the same value of the `[Main]` preset's stack, and only half
the way (its square root) [engineering choice: a ratio between two lighting models is a
direction more than an amount]. The area Cartographer calls default therefore keeps the
engine's own light.

| Mood value | From | Held to |
|---|---|---|
| tone power | Tonemapping `Linearization` ÷ `Gamma` | 0.8..1.25 |
| saturation (times Image Adjust's) | Tonemapping `Saturation` | 0.5..1.4 |
| sky brightness | Tonemapping `SkyMultiplier` | 0.6..1.6 |
| ambient light | PBR `AmbientScale` | 0.75..1.25 |
| direct light | PBR `LightingScale` | 0.75..1.25 |

A scale at or under 0 is read as a very small one [observed: The Strip's `LightingScale` is
−0.0795; what a negative scale does in NVR is unknown].

**On the screen.** The image-space pass (`imagespace.wesl`) works on display values. Before
the game's own grade, and not on the Pip-Boy screen's marked pixels: multiply by the tint
(the dark tint under lightness 0.1, the light tint over 0.7, a smooth step between), raise
to the tone power, saturate, then contrast about 0.45. HDR light above 1 takes the light
tint and the saturation. The game's own image space grade, VATS, fades and photo mode come
after it, unchanged. The three light factors go to the ambient light, the sun (or an
interior's directional light) and the sky's display scale in `update_sky`, so the display
lights the volumetric medium reads move with them.

**Over time.** Outdoors the day and night moods are blended by the sun's height (the same
−2°..3° step the bloom uses); indoors the interiors' mood. A change is eased over about a
second; the first picture has the look whole.

**Example** [observed: the values; the result is this engine's]: Hikikomori Legacy's
`DCWorld` day preset (S 0.125, B 16, dark 0.7/0.675/0.25, light 0.42/0.5/0.1, Tonemapping
Saturation 0.75, SkyMultiplier 1.0, PBR 0.8/0.25) against its default gives dark tint about
(1.09, 1.08, 0.82), light tint (0.92, 0.97, 0.73), saturation 0.69, sky ×1.6, ambient and
direct ×0.75: blue taken out of both ranges with green ahead of red in the light tones,
flat, dim and desaturated under a bright sky.

`NVF_AREA_LOOK` sets the strength for comparing: `off` or 0 none, 1 as above (the default),
up to 2.

## 5. Why not NVR's tonemapper and exposure

[observed: this engine's code] Under display-value lighting a lit surface is clipped to 1
before the tonemapper (`lights.rs`, the display patch), and the tonemapper's input mapping
(`nvf-assets/src/tone_input.wesl`) knows two curves. An exposure or operator from a preset
would act on a picture that has already lost its highlights, and each new operator would
need its inverse there. The camera's `ColorGrading` is also rewritten by `tone_presets.rs`.
So the mood is drawn after the tonemapper, as a grade, and the engine's own exposure and
operator stay.

## 6. Open

- Whether the Image Adjust reading in §4 is NVR's [hypothesis]; nothing here can settle it
  without a measurement of the original with NVR, which needs the owner's ruling.
- Keyword presets (§3).
- Weather parts of the presets (`Rain`, `NightRain` in PBR; `WeatherModifier`,
  `ToneMappingColor`): not used.

## 7. Reading the presets, step by step

What `area_look/presets.rs` is written from. Facts come from §1 and §2 above and from
`nvr-compat.md` §2; where those leave a case open the choice is ours and tagged [design].

**The three kinds of file**, all read through the load order (loose files and archives, the
winning copy), never from the game folder directly:

| File | Path under Data | Read |
|---|---|---|
| NVR's settings | `nvse\plugins\NewVegasReloaded.dll.toml` | once, when the game's data is up |
| Cartographer's map | `config\Cartographer\NVR.ini` | once, with the above |
| a preset | `config\Cartographer\NVRPresets\<name>.ini` | the first time a stack names it, then kept |

**Settings text** (the TOML and the presets alike) [observed: Hikikomori NVR's copies]:

- a line `[name]` opens a section; the section's name is compared without a leading `_` and
  without regard to case, so the TOML's `[_Shaders.Tonemapping.Main]` and a preset's
  `[Shaders.Tonemapping.Main]` are the same section;
- a line `key = value` (spaces optional) is a setting of the section open above it; keys
  are compared without regard to case;
- `#` starts a comment to the end of the line;
- a value is a number, `true` (read as 1) or `false` (read as 0); quotes around it are
  dropped. Anything else is kept as "named, no number": it still counts as the file naming
  the key (for the key rule below) and still lies over a lower layer, but gives no number
  [design];
- a key named twice in one file: the first one counts [design: the TOML format forbids it,
  so this only decides what a broken file does]; a section opened again goes on collecting
  keys;
- a line before the first section, a line without `=` or with nothing before it is
  skipped; a byte-order mark at the start of a file (this and the map) is dropped [design].

**Cartographer's map** [observed: Hikikomori NVR's `NVR.ini`; documented: `_preset.txt`]:

- `;` starts a comment; section names and keys are compared without regard to case;
- `[Main]` `Exterior=<preset>` is the default preset outdoors, `Interior=<preset>` indoors;
  only the first name of either line is taken [design: one default per side is what the
  files show];
- `[Overrides]` `<EditorID>=<preset>[,<preset>…]`: names separated by commas, spaces around
  them dropped, empty names skipped. An EditorID given twice: the later line counts
  [design].

**Which place, which line.** Indoors (the streamer holds an interior cell, or the sky has an
interior's lighting) the place is the interior cell and its EditorID picks the override
line; outdoors the current worldspace's EditorID does. A place with no EditorID, or no line,
takes the default alone. An interior never takes its worldspace's line (§2).

**The stack, lowest first:**

1. NVR's settings file (the TOML), when there is one;
2. the default preset (`Exterior` or `Interior`);
3. the override line's presets, in the order the line gives them.

A preset named twice (often the default one again on an area's line) is used once, at the
highest place it is named [documented: `nvr-compat.md` §2]. A name whose file is not in the
load order is passed over and the rest of the stack still counts (§2). Keyword presets are
not in the stack (§3).

**The key rule.** Every preset above the default one keeps only the settings whose section
and key the default preset's file names; the others are dropped before stacking
[documented: `nvr-compat.md` §2]. The TOML and the default preset are not filtered. Without
a default preset file (missing from the load order) nothing is filtered [design: there is
nothing to filter by, and dropping every preset would hide the area's own].

**Reading a value out of a stack.** The highest layer that names the section and key gives
the value; a layer that leaves it out lets the one below show.

**What the area look gets.** Two stacks, rebuilt each time the place changes (the
worldspace, the interior cell or indoors/outdoors), which is when Cartographer rebuilds
its own (on loading and on a cell change, `nvr-compat.md` §2):

- the place's stack, from which the mood is read (§4 of `nvr-compat.md`: Tonemapping,
  Image Adjust and PBR, `Main`, `Night` and `Interiors`);
- the reference stack, NVR's settings file under the default preset alone, which the
  area's PBR scales and Tonemapping `Saturation` are compared with.

With neither a TOML nor a map nor any preset file in the load order, there is no look: the
picture and the lights are the engine's own. With the TOML alone (NVR without Cartographer)
every place has the TOML's look, and its light balance is the engine's own (it is its own
reference).

The log says, at each change, which place it is, which presets were stacked (by name,
lowest first) and the mood made of them (`area look:` lines).

**History.** The first reading of these files (an earlier code base) took only the first preset of an
override line, fell back to NVR's TOML alone when one named preset was missing, and gave an
interior the `[Main]` Interior preset even when its cell had a line; and it took every key of
every preset. All four are put right in the reading above.
