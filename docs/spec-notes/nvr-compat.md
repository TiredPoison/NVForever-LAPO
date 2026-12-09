# NVR and Cartographer looks: what they do, and how this engine shows the same picture

This note is the functional description the code in `engine/nvforever/src/area_look.rs`,
`area_look/presets.rs` and `imagespace.wesl` is written from (the file reading itself, step
by step: `area-looks.md` §7).
It describes behaviour in plain language. No code of New Vegas Reloaded (NVR) or
Cartographer is in this repository, and none is to be added: the aim is the same picture,
not the same program.

Claims are tagged `[documented]` (read from the mod's own files or source, for behaviour
only, with the owner's leave), `[observed]` (measured from pictures or the installed
preset files), `[calibrated]` (fitted to reference pictures), `[hypothesis]`.

Supersedes §4 of `area-looks.md` (the first, guessed grade). Its §1 to §3 (which files,
which preset for which place) still stand, with the correction in §2 below.

## 1. What NVR does to the picture

### 1.1 The tone pass

NVR replaces the game's own final image-space pass. In order, on the lit scene [documented]:

1. the picture is raised to the power `Linearization`;
2. the game's image-space **saturation** is applied, its amount multiplied by the preset's
   `Saturation`;
3. the game's image-space **tint** is applied, its amount multiplied by `ToneMappingColor`;
4. NVR's bloom is mixed in;
5. the game's image-space **brightness** is applied, by a share `Saturation`;
6. the picture is multiplied by `Exposure` and goes through the tonemapping operator the
   preset's `TonemappingMode` picks;
7. the game's image-space **contrast**, about its average luminance, is applied by a share
   `Saturation` times `WeatherContrast`;
8. the game's fade (to black or white) is applied;
9. the picture is raised to the power 1/`Gamma`.

So `Saturation`, `ToneMappingColor` and `WeatherContrast` are not grades of their own: they
say how much of the weather's and the interior's own image-space grade is let through.

### 1.2 Mode 10, the one every Hikikomori preset uses

A shoulder on the luminance [documented]. With M = `TonemapWhitePoint` /
`TonemapBrightness` and s = `TonemapShoulder` × 0.01 × M: a luminance up to s is left as it
is; above s it approaches M, never reaching it, the faster the larger `TonemapContrast`
(the distance left to M falls off exponentially with the luminance over s, measured in
units of M − s, times `TonemapContrast`). The colour is scaled by the same factor as its
luminance, so hue and saturation pass through.

For the default preset by day (Exposure 3, Linearization 1.15, Gamma 1.3, TonemapContrast
0.325, white point 0.95, brightness 1, shoulder 1.1), steps 1, 6 and 9 alone take a grey of
0.1, 0.2, 0.5, 0.8, 1.0 to about 0.13, 0.23, 0.46, 0.61, 0.69.

Other modes exist (among them one with extra arithmetic done outside the shader). None of
the installed presets uses them; they are not translated.

### 1.3 Image Adjust

The last effect drawn, on the finished picture [documented]:

1. saturation: each colour moved from its grey by `Saturation`;
2. the picture is taken to linear light (power 2.2);
3. per channel, two copies are made: one multiplied by the `DarkColor` (also taken to the
   power 2.2, keeping its sign), weighted by how dark the channel is, and one by the
   `LightColor`, weighted by how light it is (a smooth 0-to-1 weight on the channel's own
   value); their sum is multiplied by `Brightness`;
4. the picture goes from itself towards that sum by `Strength`;
5. back to display values (power 1/2.2);
6. contrast: the picture goes from itself towards (itself stretched about 0.5 by
   `Contrast`) by `Strength`.

A colour value under zero therefore takes light away from its channel in that tone range.
With `Strength` 0.1 and `Brightness` 13.5 (the default day) the two colours act as roughly
"×(1 + 1.35 × colour^2.2 − 0.1)" on their range.

### 1.4 Day, night, interiors

Every setting has three values: `Main` (day), `Night`, `Interiors`. Indoors the
`Interiors` value is used. Outdoors each number is blended on its own between night and
day by the clock: day from one hour before the climate's sunrise ends, night from one hour
after its sunset ends, with ramps between [documented: the hours; hypothesis: the ramp's
exact shape]. The tonemapping mode is not blended.

### 1.5 The scene under the tone pass

NVR also changes what is lit [documented]:

- its light shaders multiply direct light by `LightingScale` and ambient light by
  `AmbientScale` (PBR section), with separate values for rain;
- the sky is multiplied by `SkyMultiplier` in linear light (not indoors).

### 1.6 Not used by the installed presets

The exposure effect, the lookup-table effect and (mostly) Coloring are off in every
installed preset [observed]. They are not translated.

## 2. What Cartographer does

On loading a game and on entering a cell, Cartographer builds a stack of preset files for
the place (an interior cell, or the worldspace outdoors) and applies it to NVR
[documented]: the default preset (`[Main]` `Interior` or `Exterior`), then presets for
keywords the place carries, then the presets its `[Overrides]` line names. A preset named
twice counts once, at its highest place. A file that is missing is skipped.

**A preset can set only what the default preset's file also names**: a section or a key the
default file does not have is ignored. For each key the highest layer that has it wins.

Not carried over: keyword presets (which records carry the keywords is set by other mods'
scripts), and Cartographer's interior fog distance.

## 3. The canonical look

`area_look::Profile` is the engine-independent form: for each of day, night and interiors,
the original settings as written (the tone step's seven numbers, Image Adjust's four numbers
and two colours, the three weather shares), plus the scene factors made from them. Nothing
in it depends on NVSE, on Direct3D or on the original game running.

## 4. Mapping, setting by setting

Classes: **D** direct (same meaning here), **T** translated (a formula between), **A**
approximation, **M** missing.

| NVR setting | Class | Here |
|---|---|---|
| Tonemapping `Exposure`, `Linearization`, `Gamma` | D | the look's tone step, same arithmetic, on the display-value picture before the game's own grade |
| `TonemappingMode` 10, `TonemapContrast`, `TonemapWhitePoint`, `TonemapBrightness`, `TonemapShoulder` | D | the same shoulder |
| other `TonemappingMode`s | M | no tone step is drawn; Image Adjust still is |
| the scene handed to the tone step | A | the engine's own lit picture times one gain (§6) |
| `Saturation` | A | the game's image-space saturation is multiplied by its ratio to the default preset's value, and its brightness keeps that share of its distance from 1 (the engine's picture under the default preset already shows the original's saturation, §6) |
| `ToneMappingColor` | T | the game's image-space tint amount is multiplied by it |
| `WeatherContrast` | T | the game's image-space contrast keeps a share `Saturation` × `WeatherContrast` of its distance from 1 |
| `SkyMultiplier` | T | the sky's brightness × `SkyMultiplier`^(1/2.2) (the engine's sky is in display values) |
| `HighlightSaturation`, `TonemapWhitePoint` in other modes | M | not read by mode 10 |
| Image Adjust `Strength`, `Brightness`, `Contrast`, `Saturation`, `DarkColor`, `LightColor` | D | the same six steps |
| PBR `AmbientScale`, `LightingScale` | A | the ambient and direct light move by the square root of the ratio to the default preset's value, within 0.75 to 1.25; the default preset keeps the engine's own balance |
| PBR saturation, rain sets, roughness and the other material settings | M | the engine has its own material model |
| Day/night blend | D | by the clock and the climate's sunrise and sunset, per setting |
| Bloom, Bloom Legacy, Sharpening, Volumetric Fog, Cinema, Water Lens, Precipitations, Wet World | M | not part of the area look; the files' lines are read but not used (`area-looks.md` §3) |
| Order: bloom before the tone step | A | the engine's bloom runs before its own tonemapping, the look after it |
| Cartographer stack and key rule | D | `area_look/presets.rs` (`area-looks.md` §7) |
| Cartographer keyword presets | M | §2 |
| Exposure effect, lookup table, Coloring | M | off in the installed presets |

Where the look is drawn: in the image-space pass, on display values, before the game's own
grade, never on the Pip-Boy's screen and never on the interface. With HDR output, light
above 1 is scaled as white is. `NVF_AREA_LOOK` (0 to 2, `off`) scales the whole look.

## 5. Known differences that remain

- NVR's tone pass works on its own lit scene; here it works on the engine's finished
  display picture times a gain. Shadows and highlights are distributed differently, so one
  gain cannot match every tone.
- The engine's own image-space grade is drawn after the look; in NVR its parts are woven
  into the tone pass (before and after the operator).
- Material response (PBR settings), rain and wetness sets, and bloom placement differ.
- Presets using another tonemapping mode get Image Adjust only.

## 6. Calibration

Reference pairs: the modded original through Mod Organizer with the repository's capture
plugin, and this engine, at the same position, heading, hour, field of view and weather
(`NVWastelandClear`), 1280×720 [observed]. Region medians of display luminance:

| View | Region | Original | Engine, no look |
|---|---|---|---|
| Goodsprings 12:06 | ground | 0.63 | 0.62 |
| | sky | 0.40 | 0.55 |
| Goodsprings 00:06 | ground | 0.24 | 0.20 |
| Prospector Saloon | lower half | 0.19 | 0.08 |

Solving the tone step and Image Adjust on a grey for the gain that takes the engine's median
to the original's gives 1.27 (day ground), 1.12 (night ground) and 1.37 (interior). Shot
with the look on [calibrated]:

| View | Region | Original | Gain 1.0 | 1.15 | 1.3 |
|---|---|---|---|---|---|
| Goodsprings 12:06 | ground median | 0.63 | 0.52 | 0.60 | 0.67 |
| | ground top twentieth | 0.83 | 0.73 | 0.81 | 0.87 |
| | sky median | 0.40 | 0.38 | 0.44 | 0.50 |
| Goodsprings 00:06 | ground median | 0.24 | | | 0.24 |
| Prospector Saloon | lower half median | 0.19 | | | 0.18 |

The gains used: 1.2 by day, 1.3 by night and indoors. `NVF_AREA_SCENE` overrides them (one
number, or `day,night,interiors`) for refitting.

With the preset's `Saturation` (1.5 by day) applied to the game's own saturation as
written, the noon ground came out at a saturation of 0.73 against the original's 0.54; left
at the engine's own, 0.64. Hence the ratio to the default preset's value (§4).

Still off after the fit: the day sky is a little bright (about 0.46 against 0.40), the
ground a little more saturated, and at 17:48 the engine's ground is far brighter than the
original's (the scene's light at that hour, not the look).
