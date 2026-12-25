struct Globals {
    /// The time since startup in seconds
    /// Wraps to 0 after 1 hour.
    time: f32,
    /// The delta time since the previous frame in seconds
    delta_time: f32,
    /// Frame count since the start of the app.
    /// It wraps to zero when it reaches the maximum value of a u32.
    frame_count: u32,
    @if(!NVF_SURFACE_WEATHER && SIXTEEN_BYTE_ALIGNMENT)
    _webgl2_padding: f32,
    @if(NVF_SURFACE_WEATHER)
    // NVForever surface wetness and rain, packed as two UNORM16 values.
    surface_weather: u32,
    // NVForever: the wind (globals.rs NvfWind). Direction and strength now and the frame before,
    // the gusts' displacement (xy now, zw before), and x Advanced weather on, y thunderstorm,
    // z x the frame before.
    nvf_wind: vec4<f32>,
    nvf_previous_wind: vec4<f32>,
    nvf_drift: vec4<f32>,
    nvf_weather: vec4<f32>,
    // NVForever: the first-person gear's wetness (globals.rs NvfGear): x, y the weapon in hand's
    // film and drops, z, w the Pip-Boy's; then x the drops' clock, y the streaks' clock, z the
    // arms' film.
    nvf_gear: vec4<f32>,
    nvf_gear_clock: vec4<f32>,
    // NVForever: the actors' wetness (globals.rs NvfActorWet; nvforever actor_wet.rs): x the
    // largest film or drops of any slot (plus 2 with the living drops on), y, z, w the props'
    // film, drops and clock; then slot k's film and drops in vector k / 2, xy for an
    // even k, zw for an odd one (globals.rs NVF_ACTOR_PAIRS vectors).
    nvf_actor_info: vec4<f32>,
    nvf_actor: array<vec4<f32>, 16>,
    @if(NVF_SURFACE_WEATHER) weather_params: vec4<f32>,
    @if(NVF_SURFACE_WEATHER) weather_grid: vec4<f32>,
    @if(NVF_SURFACE_WEATHER) weather_cells: array<vec4<u32>, 256>,
    @if(NVF_SURFACE_WEATHER) weather_impulses: array<vec4<f32>, 8>,
    @if(NVF_SURFACE_WEATHER) weather_radii: array<vec4<f32>, 2>
};
