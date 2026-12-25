# One wind for grass, trees, clouds and rain

What this covers: the prevailing wind everything outdoors is drawn with, the gusts it carries,
how grass gets cheaper with distance, and how rain is tied to the clouds it falls from. The
weather records drive all of it; nothing is keyed to a plugin or a weather's name.

All of it is one settings row, **Advanced weather (experimental)** (`advanced-weather`, the first row of the
Graphics tab's Advanced Weather category; `wind_field::advanced`), off by default in both looks. Its category's other rows
(`weather_options.rs`) each answer only while it is on and are on by default under it: Droplets on characters, Water streams
on characters, Droplets on the Pip-Boy screen, Lightning inside clouds, Local gusts, Ground effects, Thick fog, and Weather audio volume
(0 to 100%, the rain and wind loops and thunder). The row is read once at the start of a frame (`wind_field::latch`), the first
frame included. Off draws every part as before there was any of it. A switch while playing takes effect at the
start of the next frame, for everything in it at once; that frame still knows how the one before
was drawn (`nvf_weather.z`), and the cloud layers go over to the other clock's place whole, the
dome with its shadows.

Tags as in the spec notes: `[documented]`, `[observed]`, `[hypothesis]`, and `[design]` for our
own choices. Talks are cited by slide in presentation order; §7 lists what could be read.

## 1. Where things stood (main at 055c39e65e)

| What | Where | What it did |
|---|---|---|
| Wind strength | `fnv_world::sky::Weather::wind_speed`, blended over a fade in `tree::wind_vector` | 0-1 of WTHR DATA's byte; none indoors |
| Wind heading | `tree::wind_vector` | a code mod's vector, else SetWindDirection, else a fixed 120 degrees: WTHR has no heading `[observed]` |
| Grass waves | grass.wesl `deform` | a sine of the world position *projected on the heading*, so a turn moved every crest, the farther from the origin the farther; its travel speed came from the GRAS wave period, not from the wind |
| Trees | tree.wesl `rock` | a sine per tree, unrelated to the grass |
| Cloud dome | `sky::update_clouds` | ONAM rate x time along the mesh's U: neither wind speed nor heading |
| Cloud shadows, volumetric cover | `cloud_shadows::WindPhase`, `advance_drift` | followed the heading (integrated), not the speed |
| Archetype clouds | `cloud_archetypes::archetype_drift_uv` | the cover's drift plus a fixed 180/110 units/s that ignored the heading |
| Grass cost | grass.rs | instanced, one level of detail at every distance |
| Precipitation | weather_fx.rs, particles.rs | CPU particles about the camera; no wind, no roofs, nothing in the distance |

Already on the GPU: the grass plants' placing (48-byte records), all sway, fades and burning.
On the CPU: where plants stand, particles (simulated and rebuilt as a mesh every frame).

## 2. The wind (`wind_field.rs`, `wind_field.wesl`)

`tree::wind_vector` stays the one place that says what the wind is asked to be, with its
precedence: code mod, script heading, fixed heading. `WindState` follows it, easing a change in
over 1.5 s as a vector, so a reversal dies down and picks up again `[design]`.

- **Units**: directions are Bevy world (x, z), the way the wind blows to; game (x, y) is Bevy
  (x, -z). Strength 0-1. Gusts travel at 1,700 units/s at strength 1 `[design: 24 m/s]`.
- **Displacement** is the velocity summed over the game clock in f64, never velocity x elapsed.
  It stops when the game is paused and does not jump for waits or fast travel.
- **The gust field** is value noise fixed in the world, read at position minus displacement, in
  three bands of fixed power-of-two spacing. Weather and distance change the bands' *weights*,
  never their spacing (Feeley 64-66: scaling the coordinate makes features slide). The broad
  bands are the same for every plant, tree and level of detail; the ripples fade out by 4,000
  units, before they are too small to hold still. Uniform weather wind needs only the shared
  displacement, so Feeley's offset resets (69-82) are not used.
- **Getting it to the shaders.** Trees, shrubs, placed plants and rain streaks read it from the
  frame's globals (vendored `globals.wesl`: the wind and the displacement, now and a frame ago),
  so no material changes with the wind. Grass had its own way first and keeps it: a changed material is prepared again with everything drawn with
  it, which cost a third of the frame rate when done every frame `[observed: tree.rs]`. So a
  grass material holds a *segment*: displacement and time at the last change of wind, and the velocity
  since. The shader extrapolates with the frame's own time. A steady wind writes nothing but a
  new anchor every five minutes; a weather fade writes as often as it did before.
- The CPU has the same functions; a test runs the shader on the GPU and compares.

### Storms

The game's two thunderstorms (Honest Hearts) store hardly more wind than a clear day
`[observed]`; drawn as stored, nothing blows. `wind_field::storminess` reads a thunderstorm from
the record: rain with lightning, more the more often it strikes. A thunderstorm's wind is at least
0.35 + 0.5 x that (about 0.7 for those two) `[design]`; a harder record, a code mod's wind and
every weather without rain or lightning keep their own. Scripts still read the record's value.
Lightning and thunder come as often as the record says, with and without Advanced weather: the
storm shows in the wind, the rain and the dark, not in more strikes. The distant rain darkens and
breaks into curtains.

### Trees, shrubs and placed plants

Everything that grows answers the gust through one function (`nvf_wind_push`), so it leans and
recovers together. What differs is how far: a shrub's top moves about 20 % of its height in a
usual breeze and about half in a storm, a big tree about a third of that. Plants bend and do not
stretch. A shrub's own rock cycle is a small shiver within the lean.

Trees have waves of their own on top of the lean: the whole tree sways slowly, along the wind and
across it, with one phase for the tree taken from its place and a beat that is slower the taller
it is (`nvf_tree_sway`). The sway goes by height alone, so trunk and limbs never ripple and the
foot stays put.

- **SpeedTree** trees and shrubs (tree.wesl): the round desert shrub is placed 18,332 times.
- **Placed models** (plant_wind.wesl): creosote, yuccas, Joshua trees and the like are ordinary
  static models with no motion of their own `[observed]`. They are known by what their model and
  texture paths call them and by having cut-out foliage, so a mod's replacement at the same path
  works. Cacti, stumps and logs stay rigid.
- **Leafy heads** (model/plant.rs): a Joshua tree's head is a few large crossed cards centred on
  the end of a branch `[observed]`. Moving each corner by a phase of its own place stretched the
  cards, so the tree warbled as one sheet. Now each head is tied to the wood it grows from: it
  nods about that point on its own beat, and its leaves, by the way they point, ripple one after
  the other. A card has four corners and cannot ripple, so near the camera a tree's large cards are
  cut into 4 x 4; farther off, and with Advanced weather off, the model's own mesh is drawn.

### Clouds

No second clock: `cloud_shadows::cloud_seconds` is still the only one, kept in `WindState` and
run at `cloud_rate(strength)` seconds a second. That is 1 in a light breeze, the common
case (`USUAL_STRENGTH`), so each layer's authored ONAM speed, its parallax and its stillness (0 stays 0) are
unchanged there; 0.5 in still air, 1.6 at half strength, at most 2 `[design: a square root, since stormy
weathers' own layer speeds already carry part of the hurry]`. CloudUpgrade.ini and a code mod's
cloud speed set the rate themselves and keep the plain clock.

Heading: the dome's overhead layers are plane projections `[observed: clouds.nif, layers 0 and
3]`, so their offset can run along the wind; the fit is made from whatever mesh is installed.
Layers 1 and 2 are bands around the horizon, where U runs round the compass and no offset can
follow one heading: they keep scrolling along U. An explicit calibration
(`NVF_PLAY_DEBUG_CLOUD_SHADOW`'s fourth part) still sets the shadows' and the volume's heading.

## 3. Grass by distance (`grass_lod.rs`)

The installed model is the only source at every distance. A shape's vertices are on the GPU once
and a chunk is drawn through an index mesh, so a level of detail is *another index list over the
same vertices*: positions, UVs, colours, sway weights and the texture are the original's by
construction, and a replaced mesh or texture reaches every level because nothing is stored apart
from it.

- **Geometry**: edges collapse onto existing vertices, each card or blade on its own, never
  across a UV seam or between pieces, keeping feet and tips. Each level knows its largest error
  in units and is used only where that error is under a pixel, so a switch needs no blend.
  Shapes that are already sparse get no further level. The game's own plants have 15 to 281
  triangles `[observed: fnvtool nif scene]`, so there most of the saving is density; the
  levels are for the far denser plants of grass mods.
- **Density**: each plant has a rank from its placement alone (the lattice square, texture and
  type), shared by all its shapes and lower where it stands alone. Beyond a distance the plants
  over a threshold sink away; the threshold falls slowly, so each farther set is part of the
  nearer one (Wohllaib 26 drops three of four at a tile's edge and names the coupling to tile
  size as a limit, 50). A chunk's records are sorted by rank, so fewer plants is a smaller
  existing bucket mesh.
- **Not built**: card impostors (Feeley 95-107), since no case yet shows the index lists to be
  too dear; visible-instance compaction (Wohllaib 11-14, 22), until a profile asks for it.
- Grass has roughness 1 and reflectance 0, so it has no highlight to sparkle in the wet
  (Wohllaib 33-39): nothing to filter.

`NVF_GRASS_MERGED=1` draws every plant whole, as before. `NVF_GRASS_LOD=0` does on the instanced
path.

### Shrubs, bushes and trees by distance

- **SpeedTree** (`tree_lod.rs`): the desert shrub has 1,995 leaf cards and some 4,200 bark
  triangles, and was drawn whole at any distance. Each farther level keeps a nested, evenly spread
  part of the cards, widened to keep the crown's cover inside its outline, and drops the thinnest
  twigs: about 60, 36, 22 and 13 % of the triangles.
- **Placed plants** (`plant_lod.rs`): reduced copies made while the model loads.
- Both switch where a level's error is about a pixel, by the view's focal length and height
  (scopes too), with hysteresis. `NVF_PLANT_LOD=0` draws them whole.

## 4. Rain from its clouds

- **Which weathers**: those whose own precipitation falls now and that are marked Rainy or Snow
  (flag or class); the Rainy flag alone is enough (Honest Hearts draws its rain by script). A
  dry overcast never rains; a model of unknown kind (ash, dust) gets its authored effect only.
- **In the distance** (`rain_haze.rs`): one full-screen draw walks the view ray below
  the cloud base and gathers haze where the cover above is dense. It is drawn over the sky and
  the land and under every other blended thing, so the drops close by keep their contrast. The cover is Cloud shadows'
  own image when there is one, read straight down (Bauer 19: rain fog from the cloud map's
  density, joined to the cloud by height), never along the sun: at sunset a cloud's shadow lies
  far from the rain. Beside it, or alone without an image, a rain field moves with the clouds'
  drift: broad cells with a sharp leading edge and a lighter trail, curtains within them, fine
  streaks nearer by. Most land between cells gets little, so shafts stay apart instead of adding
  up to grey. Lower samples lie farther downwind by the fall time. It never hides more than a share
  of what the weather's fog hides, and goes to the fog's colour with distance, so no fog is drawn twice.
- **The rain here follows the field** (`LocalRain`): the same field at the camera makes the drops
  about it more or fewer (0.7 to 1.6 times, eased over seconds), so a dark shaft seen coming
  arrives as heavier rain. It reads the clouds' image beside the field, from the image's own bytes in
  memory, so nothing is read back from the GPU. After a wait, a travel or a jump of the camera it takes
  the new value at once.
- **The clouds that are drawn carry it**: the cells move with the archetype maps, the refined
  march's cover or the dome layers, whichever the settings draw, a wait's hours included, and the rain
  starts at those clouds' base with the Cloud height row in it. A change of what is drawn moves no cell.
- **Drops around the camera** (`rain_streaks.rs`): wherever rain falls, up to 20,000 drops
  drawn from the vertex index alone in a box that wraps about the camera. A drop's streak is as long
  as it falls in 6.5 ms, about 7 units in a storm, some ten times its width, so it reads as a drop
  and not a line. Lightning lights the drops with the scene and not white against it. It has
  round ends (seen along its fall it is a spot), its own size, length, opacity and one of three
  brightnesses along the streak, and across it a dark side, a light side and a highlight, as a drop
  shows the scene small and upside down. Where a streak is too thin on the screen for that it takes
  the mean. A part under a pixel is widened and made fainter alike. A drop that falls through the
  box comes back as another. The gust field thins and thickens them, so sheets of rain sweep past.
  The wind's displacement is summed, never velocity x time. Beside a weather's own rain model there
  are fewer.
- **Lamps on the rain** (`rain_light.rs`): up to sixteen lights whose range reaches the drops go into
  a small table, ranked by strength and nearness; a light fades to nothing before it loses its place, so
  one or a few lights trading the last place pop not at all. Only when more than about half the table
  crowds the last place (within a tenth of the first score left out) is their faded light given back,
  smoothly as the gap closes and whole at an exact tie: a many-way tie keeps its light and the table's
  total light changes continuously through it, while a light crossing the last place inside such a crowd
  can change by the share given back, and lights of unequal shelter trading a place can move the total a little. They light the falling drops and the
  splashes, not the distant haze: that takes the fog's colour and the lightning, and local lights reach
  the air through the local medium's own path. Each drop's corner adds up those in reach, with the engine's own falloff and cones,
  brightest with the lamp behind the drop. By day they add next to nothing. A lamp inside a building is
  left out by the roofs' grid. The drops do not see the lights' shadows, so a lamp can light drops just
  behind a wall.
- **The weather's own drops** (particles.rs): drawn towards the air's horizontal velocity,
  frame-rate independent (Feeley 38-41); gravity and the authored launch stay. Only weather
  emitters take the wind; every other effect is as it was. Rain models fall faster than
  rain (Honest Hearts' by some three times `[observed: its NIF]`), so
  a fast drop takes as much more air: near drops and far shafts lean alike, at most 45 degrees.
- **Roofs** (`rain_cover.rs`, `rain_cover_gpu.rs`): a world-anchored grid of the highest solid thing
  around the camera, at most 24 rays a frame. Squares at an edge (a roof's rim, a wall) are sampled
  again in 4 x 4 parts, so a rim is right to about 16 units; a few probes in every other square find
  an awning that runs between the centres. The grid is kept up while the ground is wet, too. The rain shaders read it as one small
  texture and test along the drop's slanted path, so wind drives rain in under an eave and a camera
  under a roof still sees the rain outside. The path goes in steps of 16 units for some 390 units
  across, then in longer ones to some 1,280 for high roofs, where a narrow one can be missed. The wet ground, which asks at every pixel, takes
  a coarser path. Where a square is not known yet, drops are drawn and no
  splash is.
- **Shelter along the wind** (`rain_cover/slant.rs`): beside the grid, 32 x 32 lines about the camera are
  each cast once along the rain's own slant, so a thick deck, a balcony, a lintel or an open doorway
  shelter what they do shelter. They share the 24 rays. A line is believed while the rain still falls
  within 8 units of it, hands over to the grid by 16, and is cast again when the slant has moved enough.
  Every answer carries how well it is known: measured along this slant, measured straight down, old,
  unknown. A measured answer that says sheltered stays sheltered; only a place nothing is known of counts
  as a little open, and where a line fades out over a square not known yet, only the part not known
  does, once. The drops, the splashes, the wet ground and the gear in hand all ask along the same
  slant, the streaks' own; the distant haze keeps its own, longer fall.
- **Impacts** (`rain_impacts.rs`): no drop is followed to the ground. 2,916 slots on a lattice fixed
  in the world each strike by the rain's rate and the gust, at a place and time of their own. The
  place is found in the scene's depth and checked against the grid, so it sits on what is seen and
  not under roofs; one whose foot would hang over an edge is left out. What the ray that found the
  surface hit says what it is: soil and cloth soak the drop up (a small dark puff), hard ground throws a
  crown and three quick droplets, a puddle (the wet ground's own noise) gives a small crown and leaves
  the rings to the wet ground; open water gets two thin rings on its own height, never a splash. Their
  number goes by the rain at the place. Within about 11 m.
- **Wet ground** (`rain_wet.rs`): a film that wets in tens of seconds and dries over minutes, and
  standing water that fills and drains more slowly; both are kept apart from the rain falling now,
  hold indoors and start dry after a travel; a wait dries or soaks them in one exact step. One
  full-screen draw darkens what the rain reaches, by slope and shelter, adds a capped sheen, and lays
  puddles on nearly flat open ground. Bright pixels are left alone.
- **Where it rained** (`rain_ground.rs`): a map of 64 x 64 cells of 48 units about the camera holds the
  film and the water of the topmost surface there, each cell stepped exactly over its own elapsed time by
  the rain at the place and its shelter. Ground under a roof stays dry after the shower, a band of heavier
  rain leaves wetter ground, and world noise makes it wet and dry in patches. The map stands for what lies
  within 16 units of that top surface; between 16 and 48 units off it, its share fades and only goes as
  far as the pixel's own shelter test (and, for puddles, its own topmost-surface test) lets the rain in,
  so a covered floor under a low platform takes nothing from the wet top while an open slope blends
  smoothly. Past the map, and past 48 units, the weather-wide stores and the pixel's own shelter answer
  as before. The splashes read the
  same map, so a puddle's crown stands where the puddle is drawn. It is
  not saved.
- **What it is made of**: darkening goes by how porous the surface is, the sheen apart from it. From the
  surface buffer where one is drawn (Screen-space reflections); else from what the cover's ray hit, on the
  surfaces that grid knows; else a bounded guess from the picture. Metal does not darken where the
  material says it is metal (the surface buffer carries its metallic) or the ray's class does; the guess
  from the picture alone can be wrong: grey soil darkens too little, a metal it cannot tell darkens.
- **Puddles** (`rain_optics.rs`): the rain's rings where it reaches them, and ripples that run with the
  wind and come in the gusts, after the rain too. Eight fixed directions are weighed by the wind, so a turn
  of it slides nothing. Each part fades before it is finer than the picture. A puddle that shows enough of
  itself traces a short way in the picture (16 steps), then takes the camera's environment cube where
  there is one, then the sky's colour. After a cut the cube is not believed for a moment. There is no
  history, so nothing trails. Puddles still follow noise and not hollows in the ground.
- **Gear in hand** (`gear_wet.rs`): the weapon held in first person and the Pip-Boy take a film, drops on
  what faces up and streaks down what is steep, and lose them over a minute or so, twice as fast indoors or
  under a roof. Each weapon keeps its own water; a holstered one goes on drying. It goes into the colour,
  roughness and normal before lighting, so every light sees it once. The Pip-Boy's lamps and needle,
  lenses and glowing texels stay as they are. Its screen is unlit, so with the Droplets on the Pip-Boy screen row the same
  drop and run patterns are laid on the picture's canvas instead (`nvf_gear_screen`): each drop bends where the picture is
  read, toward its own middle (one read, moved, held inside the canvas), with a darker rim and a small glint; runs start once
  the Pip-Boy's drops pass 0.2 [design]. Row off or dry: one uniform test and the picture as before. Snow leaves it dry. The other characters' gear and the
  third-person body are actor_wet.rs's (below).
- **Second surfaces** (`rain_cover/deep.rs`, phase 4) [design; after Weick and Zhou, "Simulating
  Tropical Weather in Far Cry 6", GDC 2022, slides 7 and 42 / guide sections 07 and 42; no code or
  numbers taken]. Before: the grid knew one surface a square, the highest, and asked everything below
  it as if a 64-unit slab hung from that top, so the road under a deck or a bridge was either dry
  through or wet through. After: the grid's rays also go on under a top and measure its underside and
  the floor beneath it (at most 4 such columns a frame, 1,024 kept, read again when they go stale);
  a place at least a second level's clear height (72 units) under its top asks the level-aware path,
  whose slab ends at the measured underside. Rain blown in under a rim now wets the floor there and
  the deck's body keeps what lies farther in dry. The drops, the wet ground (film, puddles on a
  measured lower floor), the ground's map, the gear in hand and the splashes' moving-receiver test ask
  it; where nothing is measured the answer is the old one. Only with Advanced weather.
- **Moving receivers and secondary droplets** (`rain_impacts.rs`, phase 4) [design; after the same
  talk, slide 119 / guide section 43; no code or numbers taken]. Before: a strike landed on the grid's
  top and an actor standing over it was drawn through. After: a strike whose column shows something
  standing well over the known surface (its top, or a measured lower floor) lands on that thing: an
  actor, a creature, a shrub. A steep face rejects it, a flat one takes a smaller, shorter splash whose
  look follows the surface buffer where there is one (else neutral), and nothing lands under it. Hard
  and metal strikes throw two to a few tiny droplets off the crown's rim as extra quads of the same
  draw, fewer with distance and none far off; they keep no state.
- **Actors wet** (`actor_wet.rs`, phase 4) [design; after the same talk, slides 31, 36, 40, 44, 46
  and 47 / guide sections 06, 08 to 14; no code or numbers taken]. Before: only the gear in hand got
  wet. After: the third-person body, NPCs, companions and creatures, the nearest within about 40 m,
  each keep a film and beads on their own clock (the gear's law, stepped exactly a few actors a frame),
  from the cover along the streaks' slant and the rain at the place; swimming soaks them, indoors they
  dry faster. Each shape responds by its kind (skin, hair, cloth, leather, metal, hide; glass, eyes
  and glows stay dry). The wetness reaches the NIF material through the frame's globals and a tag per
  shape, no texture. A travel or another worldspace starts them again; the first-person rig stays the
  gear's, never wet twice.
- **Wet vegetation** (`veg_wet.rs`, phase 4) [design; after the same talk, slides 53 and 136 / guide
  sections 20 and 54; no code or numbers taken]. Before: grass and trees were wetted by the ground's
  full-screen pass like any pixel, so a swaying leaf card's highlight could flicker at shelter edges and
  flat cards turned to mirrors. After: a map read at each plant's root (the ground's film at its top
  surface) gives grass, leaf cards, bark and distant billboards their own restrained look, the same on
  every level of detail. While that map is on they mark their pixels (an alpha of 253/255 in the main
  pass), and the ground's pass leaves those pixels alone, with Screen-space reflections off or on, so
  nothing is darkened twice; an edge shared with the ground takes the ground's share only. Plants
  placed as NIF models write no mark and are wetted by the ground's pass as before.

- **One owner a pixel** (phase 4) [design]: an actor's or a plant's fragment that wets itself writes one
  code (253/255) as its alpha; the wet composite reads it in a narrow band and leaves the pixel alone.
  Before: the composite wetted everything it saw. Limits: skin (its screen-space pass rewrites alpha)
  still takes the composite's film; with 8x MSAA a single edge sample of about 0.92 to 0.95 coverage can
  read as owned, which costs that edge pixel the composite; alpha-to-coverage edges from 0.96 are
  written whole while the weather is on.
- **Runoff** (`rain_runoff.rs`, phase 4) [design: an NVForever adaptation; the talk shows none]: drip
  lines are the rims of slabs the cover measured as second surfaces, at most 96, each with two stores
  in series, so drips start some seconds into the rain, run as lanes of drops (thin streams in a heavy
  band) and thin out for about 80 s after it. One draw, at most 384 lanes, lit like the drops. The
  landing cell of the ground map is fed. Before: nothing fell from an eave.
- **Open water** (`water_weather.rs`, phase 4) [design; after the same talk, guide 50, 52, 53]: the
  wind as a Beaufort number drives wave strength, chop and a wind-wave layer; the trees' gust function
  roughens the water in bands (cat's-paws); rain adds the puddles' rings; the shore wash reaches further
  onshore; whitecaps on lakes from Beaufort 3. No new geometry, pass or target. Before: the water moved
  the same in a calm and in a storm.
- **Puddle steps** (`puddle_step.rs`, phase 4) [design: an NVForever adaptation]: the player's footfall
  in standing water makes two rings in the puddle's own shading (the last 8 steps, closed form) and
  pushes the cell's shown water aside for a moment (never below 75 % of what it holds). NPCs' steps
  are not told. Before: puddles ignored feet.
- **Dust on wet ground** (`dust_wet.rs`, phase 4) [design: an NVForever adaptation; one shared wetness
  as guide 05]: emitters that raise dust (shots on soil, the air's ground dust, the splashes' soil puff,
  gust-woken tumbleweeds) thin from a moisture of 0.02 to nothing at 0.3, by the ground's own state at
  the place, so sheltered soil stays dusty. Placed dust clouds and authored dust weathers are left alone.
- **Storm fronts** (`storm_front.rs`, phase 4) [design: an NVForever adaptation; one shared signal as
  guide 05, a wind-moved weather map as guide 30]: while a rain weather fades in over a dry one, or out
  to one, the local rain share is 0 ahead of a line that crosses with the wind and the full rain behind
  it, in closed form from the engine's own fade share. Drops, haze, splashes, the ground map, runoff,
  open water, actors, the air, the rain loop and the rain weather's own particle model all read it.
  The transition's timing and target are the engine's. A travel or a load finds the front passed.
  Before: rain began everywhere at once.
- **Bolts** (`bolt.rs`, phase 4) [design; after the same talk, guide 45, 46]: each flash the original
  lightning fires may show a bolt (about 60 %; the rest stay cloud glow): a 32-segment channel by
  midpoint displacement with 2 to 4 branches, one draw of at most 96 ribbons, placed by a hash of its
  own where the rain field is heaviest. It observes the flash count and light only: no strike, random
  draw, timing or thunder is added or changed.
- **Moist air** (`air_moisture.rs`, `haze.rs`, phase 4) [design; after the same talk, guide 27, 35, 38]:
  humidity rises with the rain at the camera and falls over minutes; the weather's own fog distances are
  drawn at 0.8 to 1.2 of themselves (never nearer than 0.8, clearer than authored only for a while
  after a storm); a height-limited patchy mist forms on wet ground in humid calm air, most at night,
  added to the existing fog path and capped at 55 % of the picture. Before: the air was the weather's
  alone.
- **What is heard** (`weather_audio.rs`, phase 4) [design: an NVForever adaptation]: the rain loop's
  level follows shelter (0.3 under cover, 0.55 under metal), the field and the front; the wind loop
  dips in lulls; a step in water plays the engine's wading footstep. Gain only: the low-pass and the
  drip presence are worked out but not audible. Thunder is untouched.
- **Wet reflections** (`rain_wet.rs`, phase 4) [design; after the same talk, guide 26, 47, 48, 49]: what
  wet ground reflects where the screen trace finds nothing follows the weather's sky, takes its
  brightness from what the camera sees that way, blurs with roughness, takes the flash, and shows the
  glints of up to four nearby lamps (one table traversal, at most 25 reads a pixel).
- **After the first play test** [design; numbers tuned from pictures at a 1706 x 960 main pass upscaled to
  1440 lines, 8x MSAA, Physical lighting]:
  - *Drops* (`rain_streaks.rs`): four nested boxes of 800, 1,600, 3,200 and 6,400 units from one shift (up to
    34,000 drops, about 45 m each way instead of 11), the two far ones drawn wider (x2.2, x4.5), never
    longer. A drop is thin (a middling one 0.42 units), about the fog's colour and a little lighter, less
    under Physical lighting where that colour is the bright horizon's; a drop narrower than the fewest
    pixels is widened and loses opacity by the root of the share. Before: one 1,600 box, drops up to nine
    pixels wide and two to eight times the fog colour (thick white lines close by, nothing beyond).
  - *Splashes* (`rain_impacts.rs`): three lattices of 30, 60 and 120 units out to 780, 1,560 and 3,120
    units, each anchored by its own spacing; a far slot stands for the strikes of its larger cell, draws two
    quads, finds its ground from the cover inside the grid and from the depth buffer past it, and has no
    moving receivers or droplets. On soil the foot darkens the ground. 227,448 vertices (157,464 before).
  - *Gear* (`gear_wet.rs`): the weapon that is drawn is the one that wets (`in_hand`); before, the store
    followed combat's id and a drawn weapon could stay dry. Beads run: from drops of 0.4 a column's bead
    slides down under gravity with a trail, faster on steep faces. Every bead has a darker rim and a lit cap,
    so it shows on dark sealed metal, where a bent normal alone had nothing sharp to reflect.
  - *Props* (`rain_beads.wesl`, in the wet composite): sealed or metal surfaces the composite wets (a known
    sealed material, the cover's Metal class, or a face of a body under a metal top) hold resting drops on
    near-level faces and beads running down steep ones, world anchored, faded under 1.2 pixels and past
    30 m. Limits: glass reads as Hard and gets none; the body test is by the cover grid and leaves gaps.
- **Not built in phase 4**: drops shed by gusts from wet plants are simulated but not drawn; placed
  plants (the NIF material) take no wet look of their own; splash droplets from a step; drip sound.
### Lightning in the clouds (`cloud_flash.rs`)

When, how often and how brightly lightning flashes, its colour and the thunder after it are the weather's
own and draw the same random numbers as before. With Advanced weather a flash also has a place in the
clouds, from a hash of its number, and lights them strongest about it. On volumetric clouds the light is
added after the clouds' history is written, so it leaves no trail; on the dome layers it shapes the glow.

With the **Lightning inside clouds** row the glow also tells where the cloud lies against the flash, from the far image's own
distance and alpha, with no march: a cloud in front of the flash is backlit (bright thin rims, dim thick cores), one about it
glows from inside, one beyond it shows a weaker lit face, each falling off with the ray's miss distance and the depth between.
The dome layers pass the flash through their thin parts, and the archetype clouds take the glow's place, so reflections agree.
Never brighter than the glow without the row; row off, the arithmetic as before [design; after Bauer, slides 38-41 as our notes
index them, details unverified: inspiration only, no code or numbers taken].

## 5. Coupling to be careful with

Local disturbances never change this wind and cannot steer clouds, rain or cloud shadows. They are a list of their own beside
it, below.
Grass fire reads `tree::wind_vector` as before. Scripts read the same values as before.

### Local gusts (`local_wind.rs`, `wind_field.wesl`)

With the **Local gusts** row, up to eight short-lived sources are kept about the camera and published in the frame's globals
(`nvf_local_wind`): a sphere each, blowing one way, outwards, or round an axis, strongest inside and nothing at its reach. They
come from events the game already sends: a shot (ahead of the muzzle), an explosion (outwards, by its radius), the player's
swing, an actor's blow, and the wake of the nearest moving actors. Each rises, holds and decays exponentially and is carried
downwind by a share of the weather's wind. Grass, trees and placed plants lean by the local air on top of the gust's lean, in a
calm too, by the weights the gust's lean has (feet and trunks stand), bent and not stretched; particles in world space that are
not the weather's own are pushed along it, never slowed. Sources are not blocked by walls. With no source alive, or the row off,
each consumer pays one uniform test [design; a few shared sources of three kinds after Feeley; a compact list and not a
simulated volume is our choice; every number is ours].

### Ground probes (`ground_probe.rs`, `ground_fx.rs`)

With the **Ground effects** row, 128 probes in two toroidal 8x8 rings (192 and 768 units apart) sit on a world-anchored lattice
about the camera. A probe reads, on a budget of 64 reads a second, the terrain's height and slope, the landscape material,
water, overhead cover (the rain's cover grid, which then refreshes its roof tops at 120 rays a second in dry weather) and
wetness; it casts no ray of its own. `ground_fx.rs` turns the readings into strengths for mist (hollows, water, calm and humid
air), blown dust (dry open soil in wind) and insects (by plants), each with a two-threshold gate and exponential easing, weighed
by distance. Mist and dust thicken the local air medium's two ground densities (`medium_air_local.rs`), so they draw only with
Volumetric light under Physical lighting. `ground_spawn.rs` draws the rest at the probes' sites in one instanced draw of procedural sprites, with no texture and no
per-sprite simulation (motion is worked out in the vertex shader from the site, its seed, the time and the wind): insects over
plants on warm calm days, leaf litter lifted from vegetated ground in wind, and sand streaks along dry bare ground, each turned
and carried by the weather's wind and the local gusts; at most 2048 sprites, fewer with distance [design, our own; a public
commentary on Alan Wake 2 describes ground triggers that read the ground and its material over time and spawn such effects
turned to the wind, with no method given]. A sprite stands on the probe's centre height, so it can float or sink on a slope.
Rain splashes stay
`rain_impacts.rs`'s. Row off: the storage is dropped and the densities are their inputs, bit for bit [design, NVForever's own:
no first-hand description of another game's probe system was read].

Code Mods: none of these rows has a hook yet; `LocalWind` (a push at a place) and `GroundProbes` (a reading at a place) are
the seams one would use.

### Thick fog (`ground_dust.wesl`, `medium_air_local.wesl`)

With the **Thick fog** row the local air medium's ground mist and dust approximate light scattered more than once. The sun's
light in them is the sum of three octaves of their two-lobe phase: each later octave has half the lobe sharpness and half the
share of the one before, and sees the sun through 0.4 of its optical depth; the shares are normalised to sum to 1. The depth
toward the sun is an estimate at the sample, not a march: the local extinction times the layer's scale height, over the sine of
the sun's elevation (floored at 0.1, so at most ten scale heights). Thin haze is at most about 1.19 times as bright as before to
the side of the sun and about 0.8 times toward it (tested under 1.25 in any direction, and within 5 % over all directions); deep
haze goes dimmer and flatter, and its ambient light gains up to 35 %. It draws only with Volumetric light under Physical
lighting, costs three exponentials a haze sample and no pass, texture or binding, and leaves the lamps' halos and the display
composite as they were. Row off: one test of the uniform's `header.w`, and the terms from before the row [design, NVForever's
own, every number by eye: summing octaves of single scattering is widely published, e.g. Wrenninge, Kulla and Lundqvist, "Oz:
The Great and Volumetric", SIGGRAPH 2013; Remedy's public description of Alan Wake 2 says only that its fog "approximates
multiple light scattering" and gives no method, so the method here is ours].

### Particle depth blending (`particle_moments.rs`, `nif_material.wesl`)

The row "particle-depth", off by default also with Advanced weather on. [design] throughout;
the idea is moment-based order-independent transparency (Münstermann, Krumpen, Klein and
Peters, "Moment-Based Order-Independent Transparency", 2018), cut down to what one image and
the engine's existing pipelines hold. None of it was looked at in the running game yet.

**Before, and with the row off.** A particle system is one blended mesh in the sorted
transparent pass. The sort is per mesh, by one point, so two systems that pass through each
other are drawn one wholly over the other and swap in one frame.

**With the row on.** Every alpha-blended system of `particles.rs` is drawn three times from the
same mesh (`NifSurface::moment`, a pipeline key and no shader value):

1. *Moments*, before the transparent pass, into an image of the view's own format: per pixel
   the sum of each fragment's absorbance `-ln(1 - alpha)`, of that times the depth, and of that
   times the depth squared. The depth is the octaves of distance past the near plane over 20.
2. *Hide*, the system's own draw at its place in the sorted pass: no colour, its alpha only. It
   dims what is behind it; the product of dimmings does not depend on the order, and a pane of
   glass between two systems is dimmed by the nearer one alone, as before.
3. *Colour*, after the transparent pass, added: each fragment's colour times its alpha times
   the transmittance of the particles nearer than it, read from the moments. The fragment's own
   part is taken out of the sums first; the others' absorbance is taken as an even slab about
   its mean depth, as wide as its variance says. One and two fragments in a pixel come out
   exact, more are an estimate, and systems that cross fade through each other.

The colour draw reads the moments through the view's transmission texture, which every NIF
pipeline already binds: the moment image is copied over the frame copy once the transparent
pass (and FSR's particle layer, which reads that copy) is done. No bind group layout changed.
The transparent pass leaves the two added draws out by a skip list
(`MainTransparentPassSkips`, a patch to the vendored pass: empty, the phase is drawn in one
call as upstream).

**Where it does not apply.** One sample per pixel and an HDR view only (MSAA, or Light glow
off: the pipelines take no role and the system is drawn once, as before). Additive and
multiplied particles do not depend on the order and are untouched. The effect shaders' particles
(`effect_particles.rs`) use Bevy's own material and are untouched.

**Cost.** Three draws of each blended system where there was one, a full-screen copy per view
that draws any, and one image of the view's size. Nothing at all while the row is off or no
blended particle is in view.

**Known limits.** The colour is added after every other transparent shape, so glass nearer than
smoke does not tint the smoke. The sum of the shares is not renormalised to the pixel's
coverage, so a deep stack of particles can come out a little brighter or darker than the sorted
blend. Half-float sums limit how finely two nearby depths are told apart (about 6% of the
distance).

`NVF_PARTICLE_MOMENTS=log` logs the number of systems paired.

## 6. Test aids

`NVF_PLAY_TEST_WIND=<0-1>[,<game degrees>]`, `NVF_PLAY_TEST_WIND=sweep[,<seconds>]`;
`NVF_WIND_FIELD=0`; `NVF_GRASS_LOD=0`; `NVF_PLANT_LOD=0`; `NVF_RAIN_STREAKS=0`; `NVF_GRASS_MERGED=1`; `NVF_RAIN_HAZE=0|cover|only|log`;
`NVF_RAIN_IMPACTS=0|count`; `NVF_RAIN_WET=0|full` (full starts soaked), and a view of its parts
`class`, `film`, `water`, `reflect` (joined by commas); `NVF_RAIN_LIGHT=0`, `NVF_RAIN_LIGHT_LOG=1`;
`NVF_GEAR_WET=0|full|<0-1>`; `NVF_ACTOR_WET=0|full|<0-1>`; `NVF_VEG_WET=0|full`,
`NVF_VEG_DROPS=1`; `NVF_RAIN_RUNOFF=0|log`; `NVF_DUST_WET=0|log`; `NVF_STORM_FRONT=0`; `NVF_BOLT=0|always|log`; `NVF_AIR_MOISTURE=0|full|mist`; `NVF_WEATHER_AUDIO=0|log`; `NVF_GROUND_PROBES=log`; `NVF_GROUND_FX=0|log|<gain>`; `NVF_GROUND_SPAWN=0|log`. Five
strengths to compare at: 0, 0.1, 0.2, 0.5, 1.

## 7. Sources

Read in full with notes: Bauer, *Creating the Atmospheric World of Red Dead Redemption 2*, and
Feeley, *Interactive Wind and Vegetation in God of War* (SIGGRAPH 2019). Wohllaib, *Procedural
Grass in Ghost of Tsushima* (GDC 2021): the slides are a draft with several placeholder pages;
its wind is from a public machine transcript. For the rain, concepts only: Tatarchuk, *Artist-Directable Real-Time Rain Rendering in City Environments*
(ATI ToyShop); Garg and Nayar on rain streaks; Wronski, *Assassin's Creed IV* (2014); Weick and
Zhou, *Far Cry 6* (GDC 2022); Lagarde's "Water drop" notes (*Remember Me*). Rockenbeck, *Blowing from the West* (GDC 2021):
titles and diagrams only. The recordings were not watched. Everything here is our own code;
where a talk gives no number, the number is ours.
