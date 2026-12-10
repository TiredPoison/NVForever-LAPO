//! The acoustics boundary: what the advanced renderer (`crate::audio_stage`) asks of an
//! HRTF library, in the library's own terms (a listener's HRTF at one rate and block
//! size, [`Hrtf`]; one binaural effect a voice, [`BinauralVoice`]) and with no type of the
//! library in it [design: the advanced audio proposal, Phase P decision "own minimal
//! binding"]. The implementation is NVForever's own binding to Steam Audio's C API
//! (`phonon`, Apache-2.0), loaded at run time; an AudioNimbus-backed one would give the
//! same two types the same methods, and nothing outside this file and `acoustics/` would
//! change. Keep it so: no handle, struct or constant of the library leaves this module.
//!
//! And what the "World geometry" row asks of it ([`DirectScene`]): a scene of triangle
//! meshes with a material each triangle, and how much of each of a set of sources the
//! listener has in view through it (the library's direct simulation: volumetric
//! occlusion and transmission). Lengths are metres. One thread at a time; the engine
//! runs it on a thread of its own (`crate::audio_geometry`).
//!
//! **The library is not part of NVForever.** It is looked for at start ([`library_path`]:
//! `NVF_PHONON` when set, else `phonon.dll` beside the game's executable). Without it the
//! advanced renderer still plays, with plain left and right in place of the HRTF; one log
//! line says so. On systems other than Windows there is no binding yet and [`Hrtf::load`]
//! says so.
//!
//! How it reaches a player: the Nuclear Sunset fork's Windows archive carries Valve's
//! `phonon.dll` (53 MB) beside the executable with `licenses\steam-audio\` (the fork
//! owner's decision, 2026-12-10; `tools/nuclear-sunset/package.ps1`, the notices in
//! `tools/release/steam-audio/`). The file is not in the repository and the engine never
//! downloads it. For the main project it is undecided (its owner's call, proposal
//! decision 4): the library holds binary-only third-party parts, and the project's
//! licence is GPL-3.0-or-later.

#[cfg(windows)]
mod phonon;

use std::path::{Path, PathBuf};

/// The variable naming the library's file for a run (a test aid and a tester's way in).
pub const LIBRARY_ENV: &str = "NVF_PHONON";

/// Where the library is looked for: [`LIBRARY_ENV`], else `phonon.dll` beside the
/// executable.
pub fn library_path() -> Option<PathBuf> {
    if let Some(named) = std::env::var_os(LIBRARY_ENV).filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(named));
    }
    Some(std::env::current_exe().ok()?.parent()?.join("phonon.dll"))
}

/// How an effect looks up a direction between the measured ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interpolation {
    Nearest,
    Bilinear,
}

#[cfg(windows)]
mod bound {
    use super::{phonon, Interpolation};
    use std::ffi::{c_char, CStr};
    use std::path::Path;
    use std::ptr::null_mut;
    use std::sync::Arc;

    unsafe extern "system" fn log(level: i32, message: *const c_char) {
        if !message.is_null() {
            // SAFETY: the library passes a NUL-terminated string that lives for the call.
            let text = unsafe { CStr::from_ptr(message) }.to_string_lossy();
            bevy::log::debug!("steam audio [{level}]: {}", text.trim_end());
        }
    }

    pub(super) struct Library {
        api: phonon::Api,
        context: phonon::Handle,
        hrtf: phonon::Handle,
        pub(super) rate: u32,
        pub(super) block: usize,
    }

    // SAFETY: the handles are reference-counted objects of the library, used after
    // creation only to create effects and as an argument of `apply`; Phase P ran that
    // from eight threads at once [observed: slower when shared, never wrong]. The header
    // does not say so in words.
    unsafe impl Send for Library {}
    // SAFETY: as above.
    unsafe impl Sync for Library {}

    impl Drop for Library {
        fn drop(&mut self) {
            // SAFETY: both handles were created by this library and are released once.
            unsafe {
                (self.api.iplHRTFRelease)(&mut self.hrtf);
                (self.api.iplContextRelease)(&mut self.context);
            }
        }
    }

    pub(super) fn load(dll: &Path, rate: u32, block: usize) -> Result<Arc<Library>, String> {
        let api = phonon::Api::load(dll)?;
        let mut settings = phonon::ContextSettings { version: phonon::VERSION, log_callback: Some(log), allocate_callback: None, free_callback: None, simd_level: phonon::SIMD_AVX2, flags: 0 };
        let mut context = null_mut();
        // SAFETY: `settings` and `context` are valid for the call; the callback lives for the run.
        let status = unsafe { (api.iplContextCreate)(&mut settings, &mut context) };
        if status != phonon::STATUS_SUCCESS || context.is_null() {
            return Err(format!("no context (status {status}): is the library version {:#x}?", phonon::VERSION));
        }
        let mut audio = phonon::AudioSettings { sampling_rate: rate as i32, frame_size: block as i32 };
        let mut hrtf_settings = phonon::HrtfSettings { kind: phonon::HRTFTYPE_DEFAULT, sofa_file_name: std::ptr::null(), sofa_data: std::ptr::null(), sofa_data_size: 0, volume: 1.0, norm_type: phonon::HRTFNORM_NONE };
        let mut hrtf = null_mut();
        // SAFETY: all pointers are valid for the call; `context` was just created.
        let status = unsafe { (api.iplHRTFCreate)(context, &mut audio, &mut hrtf_settings, &mut hrtf) };
        if status != phonon::STATUS_SUCCESS || hrtf.is_null() {
            // SAFETY: `context` was created above and is released once.
            unsafe { (api.iplContextRelease)(&mut context) };
            return Err(format!("no HRTF (status {status})"));
        }
        Ok(Arc::new(Library { api, context, hrtf, rate, block }))
    }

    pub(super) struct Effect {
        library: Arc<Library>,
        effect: phonon::Handle,
    }

    // SAFETY: an effect is used by one thread at a time (`apply` takes `&mut self`).
    unsafe impl Send for Effect {}

    impl Effect {
        pub(super) fn new(library: &Arc<Library>) -> Result<Effect, String> {
            let library = library.clone();
            let mut audio = phonon::AudioSettings { sampling_rate: library.rate as i32, frame_size: library.block as i32 };
            let mut settings = phonon::BinauralEffectSettings { hrtf: library.hrtf };
            let mut effect = null_mut();
            // SAFETY: all pointers are valid for the call; the context and HRTF are alive.
            let status = unsafe { (library.api.iplBinauralEffectCreate)(library.context, &mut audio, &mut settings, &mut effect) };
            if status != phonon::STATUS_SUCCESS || effect.is_null() {
                return Err(format!("no binaural effect (status {status})"));
            }
            Ok(Effect { library, effect })
        }

        pub(super) fn apply(&mut self, direction: [f32; 3], interpolation: Interpolation, input: &[f32], left: &mut [f32], right: &mut [f32]) {
            let block = self.library.block;
            assert!(input.len() == block && left.len() == block && right.len() == block, "one block each");
            let mut params = phonon::BinauralEffectParams {
                direction: phonon::Vector3 { x: direction[0], y: direction[1], z: direction[2] },
                interpolation: if interpolation == Interpolation::Bilinear { phonon::INTERP_BILINEAR } else { phonon::INTERP_NEAREST },
                spatial_blend: 1.0,
                hrtf: self.library.hrtf,
                peak_delays: null_mut(),
            };
            // The library reads `input` only; its buffer type has no const.
            let mut in_channels = [input.as_ptr().cast_mut()];
            let mut out_channels = [left.as_mut_ptr(), right.as_mut_ptr()];
            let mut inp = phonon::AudioBuffer { num_channels: 1, num_samples: block as i32, data: in_channels.as_mut_ptr() };
            let mut out = phonon::AudioBuffer { num_channels: 2, num_samples: block as i32, data: out_channels.as_mut_ptr() };
            // SAFETY: the effect is alive and ours alone; each channel pointer covers
            // `block` samples (asserted) and the output does not overlap the input (the
            // borrows).
            unsafe { (self.library.api.iplBinauralEffectApply)(self.effect, &mut params, &mut inp, &mut out) };
        }

        pub(super) fn tail(&self) -> usize {
            // SAFETY: the effect is alive.
            unsafe { (self.library.api.iplBinauralEffectGetTailSize)(self.effect) }.max(0) as usize
        }
    }

    impl Drop for Effect {
        fn drop(&mut self) {
            // SAFETY: created by this library, released once, before the library's own
            // handles (the effect holds the library's `Arc`).
            unsafe { (self.library.api.iplBinauralEffectRelease)(&mut self.effect) }
        }
    }

    pub(super) struct Scene {
        library: Arc<Library>,
        scene: phonon::Handle,
        simulator: phonon::Handle,
        /// By the number [`Scene::add_mesh`] gave.
        meshes: Vec<phonon::Handle>,
        sources: Vec<phonon::Handle>,
        max_sources: usize,
        samples: i32,
        dirty: bool,
    }

    // SAFETY: the scene, the simulator and their meshes and sources are used by one
    // thread at a time (every method takes `&mut self`); the context they were made in
    // is the library's, which is shared (above).
    unsafe impl Send for Scene {}

    fn v3(p: [f32; 3]) -> phonon::Vector3 {
        phonon::Vector3 { x: p[0], y: p[1], z: p[2] }
    }

    /// Axes of no meaning to occlusion, at `origin`.
    fn at(origin: [f32; 3]) -> phonon::CoordinateSpace3 {
        phonon::CoordinateSpace3 { right: v3([1.0, 0.0, 0.0]), up: v3([0.0, 0.0, 1.0]), ahead: v3([0.0, 1.0, 0.0]), origin: v3(origin) }
    }

    impl Scene {
        pub(super) fn new(library: &Arc<Library>, max_sources: usize, samples: usize) -> Result<Scene, String> {
            let library = library.clone();
            let api = &library.api;
            // SAFETY: a struct of numbers and pointers, for which all zeros is "none".
            let mut settings: phonon::SceneSettings = unsafe { std::mem::zeroed() };
            settings.kind = phonon::SCENETYPE_DEFAULT;
            let mut scene = null_mut();
            // SAFETY: the pointers are valid for the call; the context is alive.
            let status = unsafe { (api.iplSceneCreate)(library.context, &mut settings, &mut scene) };
            if status != phonon::STATUS_SUCCESS || scene.is_null() {
                return Err(format!("no scene (status {status})"));
            }
            let mut sim = phonon::SimulationSettings {
                flags: phonon::SIMULATION_DIRECT,
                scene_type: phonon::SCENETYPE_DEFAULT,
                reflection_type: 0,
                max_num_occlusion_samples: samples.max(1) as i32,
                // What only reflections read: the least that is still a number.
                max_num_rays: 64,
                num_diffuse_samples: 8,
                max_duration: 0.1,
                max_order: 1,
                max_num_sources: max_sources.max(1) as i32,
                num_threads: 1,
                ray_batch_size: 1,
                num_vis_samples: 1,
                sampling_rate: library.rate as i32,
                frame_size: library.block as i32,
                open_cl_device: null_mut(),
                radeon_rays_device: null_mut(),
                tan_device: null_mut(),
            };
            let mut simulator = null_mut();
            // SAFETY: as above.
            let status = unsafe { (api.iplSimulatorCreate)(library.context, &mut sim, &mut simulator) };
            if status != phonon::STATUS_SUCCESS || simulator.is_null() {
                // SAFETY: created above, released once.
                unsafe { (api.iplSceneRelease)(&mut scene) };
                return Err(format!("no simulator (status {status})"));
            }
            // SAFETY: both were just created.
            unsafe {
                (api.iplSceneCommit)(scene);
                (api.iplSimulatorSetScene)(simulator, scene);
                (api.iplSimulatorCommit)(simulator);
            }
            Ok(Scene { library, scene, simulator, meshes: Vec::new(), sources: Vec::new(), max_sources: max_sources.max(1), samples: samples.max(1) as i32, dirty: false })
        }

        pub(super) fn add_mesh(&mut self, mesh: &super::MeshData) -> Result<usize, String> {
            let mut vertices: Vec<phonon::Vector3> = mesh.vertices.iter().map(|&v| v3(v)).collect();
            let mut triangles: Vec<phonon::Triangle> = mesh.triangles.iter().map(|t| phonon::Triangle { indices: [t[0] as i32, t[1] as i32, t[2] as i32] }).collect();
            let mut material_of: Vec<i32> = mesh.material_of.iter().map(|&m| m as i32).collect();
            // Absorption and scattering are read by reflections only.
            let mut materials: Vec<phonon::Material> = mesh.transmission.iter().map(|&t| phonon::Material { absorption: [0.1, 0.2, 0.3], scattering: 0.05, transmission: t.map(|v| v.clamp(0.0, 1.0)) }).collect();
            let mut settings = phonon::StaticMeshSettings {
                num_vertices: vertices.len() as i32,
                num_triangles: triangles.len() as i32,
                num_materials: materials.len() as i32,
                vertices: vertices.as_mut_ptr(),
                triangles: triangles.as_mut_ptr(),
                material_indices: material_of.as_mut_ptr(),
                materials: materials.as_mut_ptr(),
            };
            let mut made = null_mut();
            // SAFETY: every pointer covers the count beside it and lives through the
            // call (the library copies what it keeps); the indices were checked by the
            // caller ([`super::DirectScene::add_mesh`]).
            let status = unsafe { (self.library.api.iplStaticMeshCreate)(self.scene, &mut settings, &mut made) };
            if status != phonon::STATUS_SUCCESS || made.is_null() {
                return Err(format!("no mesh (status {status})"));
            }
            Ok(self.keep(made))
        }

        /// Puts a mesh just made into the scene; its number.
        fn keep(&mut self, made: phonon::Handle) -> usize {
            // SAFETY: both are alive.
            unsafe { (self.library.api.iplStaticMeshAdd)(made, self.scene) };
            self.dirty = true;
            let id = match self.meshes.iter().position(|m| m.is_null()) {
                Some(free) => free,
                None => {
                    self.meshes.push(null_mut());
                    self.meshes.len() - 1
                }
            };
            self.meshes[id] = made;
            id
        }

        pub(super) fn save_mesh(&mut self, id: usize) -> Option<Vec<u8>> {
            let mesh = *self.meshes.get(id).filter(|m| !m.is_null())?;
            let api = &self.library.api;
            let mut settings = phonon::SerializedObjectSettings { data: null_mut(), size: 0 };
            let mut object = null_mut();
            // SAFETY: the pointers are valid for the call; the context is alive.
            let status = unsafe { (api.iplSerializedObjectCreate)(self.library.context, &mut settings, &mut object) };
            if status != phonon::STATUS_SUCCESS || object.is_null() {
                return None;
            }
            // SAFETY: the mesh and the object are alive; the object's bytes are its own
            // until it is released, and are copied out before that.
            let bytes = unsafe {
                (api.iplStaticMeshSave)(mesh, object);
                let (data, size) = ((api.iplSerializedObjectGetData)(object), (api.iplSerializedObjectGetSize)(object));
                let bytes = (!data.is_null() && size > 0).then(|| std::slice::from_raw_parts(data, size).to_vec());
                (api.iplSerializedObjectRelease)(&mut object);
                bytes
            };
            bytes
        }

        pub(super) fn load_mesh(&mut self, bytes: &[u8]) -> Result<usize, String> {
            let api = &self.library.api;
            let mut copy = bytes.to_vec();
            let mut settings = phonon::SerializedObjectSettings { data: copy.as_mut_ptr(), size: copy.len() };
            let mut object = null_mut();
            // SAFETY: `copy` lives until the object is released below.
            let status = unsafe { (api.iplSerializedObjectCreate)(self.library.context, &mut settings, &mut object) };
            if status != phonon::STATUS_SUCCESS || object.is_null() {
                return Err(format!("no serialized object (status {status})"));
            }
            let mut made = null_mut();
            // SAFETY: the scene and the object are alive; no progress is asked for.
            let status = unsafe {
                let status = (api.iplStaticMeshLoad)(self.scene, object, null_mut(), null_mut(), &mut made);
                (api.iplSerializedObjectRelease)(&mut object);
                status
            };
            if status != phonon::STATUS_SUCCESS || made.is_null() {
                return Err(format!("no mesh from the saved bytes (status {status})"));
            }
            Ok(self.keep(made))
        }

        pub(super) fn remove_mesh(&mut self, id: usize) {
            let Some(mesh) = self.meshes.get_mut(id).filter(|m| !m.is_null()) else { return };
            // SAFETY: the mesh was added to this scene and is released once.
            unsafe {
                (self.library.api.iplStaticMeshRemove)(*mesh, self.scene);
                (self.library.api.iplStaticMeshRelease)(mesh);
            }
            *mesh = null_mut();
            self.dirty = true;
        }

        pub(super) fn run(&mut self, listener: [f32; 3], sources: &[super::SourceAt], out: &mut Vec<super::Blocked>) {
            out.clear();
            let api = &self.library.api;
            let n = sources.len().min(self.max_sources);
            while self.sources.len() < n {
                let mut settings = phonon::SourceSettings { flags: phonon::SIMULATION_DIRECT };
                let mut source = null_mut();
                // SAFETY: the pointers are valid for the call; the simulator is alive.
                let status = unsafe { (api.iplSourceCreate)(self.simulator, &mut settings, &mut source) };
                if status != phonon::STATUS_SUCCESS || source.is_null() {
                    break;
                }
                // SAFETY: both are alive.
                unsafe { (api.iplSourceAdd)(source, self.simulator) };
                self.sources.push(source);
                self.dirty = true;
            }
            let n = n.min(self.sources.len());
            if self.dirty {
                self.dirty = false;
                // SAFETY: both are alive and nothing else is using them (`&mut self`).
                unsafe {
                    (api.iplSceneCommit)(self.scene);
                    (api.iplSimulatorCommit)(self.simulator);
                }
            }
            // SAFETY: a struct of numbers and pointers, for which all zeros is "none".
            let mut shared: phonon::SimulationSharedInputs = unsafe { std::mem::zeroed() };
            shared.listener = at(listener);
            // SAFETY: the simulator is alive; `shared` lives through the call.
            unsafe { (api.iplSimulatorSetSharedInputs)(self.simulator, phonon::SIMULATION_DIRECT, &mut shared) };
            for (i, &source) in self.sources.iter().enumerate() {
                // SAFETY: as `shared`; the models are the library's defaults (type 0).
                let mut inputs: phonon::SimulationInputs = unsafe { std::mem::zeroed() };
                if let Some(s) = sources.get(i).filter(|_| i < n) {
                    inputs.flags = phonon::SIMULATION_DIRECT;
                    inputs.direct_flags = phonon::DIRECT_OCCLUSION_TRANSMISSION;
                    inputs.source = at(s.at);
                    inputs.occlusion_type = phonon::OCCLUSION_VOLUMETRIC;
                    inputs.occlusion_radius = s.radius.max(0.01);
                    inputs.num_occlusion_samples = self.samples;
                    // One surface, as the rays count it: a wall is a box with two faces, and
            // more would take its material's loss twice.
            inputs.num_transmission_rays = 1;
                } else {
                    // A spare: nothing is worked out for it.
                    inputs.source = at(listener);
                }
                // SAFETY: the source is alive; `inputs` lives through the call.
                unsafe { (api.iplSourceSetInputs)(source, phonon::SIMULATION_DIRECT, &mut inputs) };
            }
            // SAFETY: the simulator is alive and ours alone.
            unsafe { (api.iplSimulatorRunDirect)(self.simulator) };
            for &source in &self.sources[..n] {
                // SAFETY: all zeros is "none"; the library fills the direct part.
                let mut outputs: phonon::SimulationOutputs = unsafe { std::mem::zeroed() };
                // SAFETY: the source is alive; `outputs` lives through the call.
                unsafe { (api.iplSourceGetOutputs)(source, phonon::SIMULATION_DIRECT, &mut outputs) };
                out.push(super::Blocked { open: outputs.direct.occlusion, through: outputs.direct.transmission });
            }
        }
    }

    impl Drop for Scene {
        fn drop(&mut self) {
            let api = &self.library.api;
            // SAFETY: each was created here and is released once, the sources and the
            // meshes before what holds them; the library outlives them (the `Arc`).
            unsafe {
                for source in &mut self.sources {
                    (api.iplSourceRemove)(*source, self.simulator);
                    (api.iplSourceRelease)(source);
                }
                for mesh in self.meshes.iter_mut().filter(|m| !m.is_null()) {
                    (api.iplStaticMeshRemove)(*mesh, self.scene);
                    (api.iplStaticMeshRelease)(mesh);
                }
                (api.iplSimulatorRelease)(&mut self.simulator);
                (api.iplSceneRelease)(&mut self.scene);
            }
        }
    }
}

#[cfg(not(windows))]
mod bound {
    use super::Interpolation;
    use std::path::Path;
    use std::sync::Arc;

    pub(super) struct Library {
        pub(super) rate: u32,
        pub(super) block: usize,
    }

    pub(super) fn load(_: &Path, _: u32, _: usize) -> Result<Arc<Library>, String> {
        Err("no HRTF library binding on this system yet".to_string())
    }

    pub(super) struct Effect;

    impl Effect {
        pub(super) fn new(_: &Arc<Library>) -> Result<Effect, String> {
            Err("no HRTF library binding on this system yet".to_string())
        }

        pub(super) fn apply(&mut self, _: [f32; 3], _: Interpolation, _: &[f32], _: &mut [f32], _: &mut [f32]) {}

        pub(super) fn tail(&self) -> usize {
            0
        }
    }

    pub(super) struct Scene;

    impl Scene {
        pub(super) fn new(_: &Arc<Library>, _: usize, _: usize) -> Result<Scene, String> {
            Err("no acoustics library binding on this system yet".to_string())
        }

        pub(super) fn add_mesh(&mut self, _: &super::MeshData) -> Result<usize, String> {
            Err("no acoustics library binding on this system yet".to_string())
        }

        pub(super) fn remove_mesh(&mut self, _: usize) {}

        pub(super) fn save_mesh(&mut self, _: usize) -> Option<Vec<u8>> {
            None
        }

        pub(super) fn load_mesh(&mut self, _: &[u8]) -> Result<usize, String> {
            Err("no acoustics library binding on this system yet".to_string())
        }

        pub(super) fn run(&mut self, _: [f32; 3], _: &[super::SourceAt], out: &mut Vec<super::Blocked>) {
            out.clear();
        }
    }
}

/// The listener's HRTF at one rate and block size. Cheap to clone; made off the audio
/// thread.
#[derive(Clone)]
pub struct Hrtf(std::sync::Arc<bound::Library>);

impl std::fmt::Debug for Hrtf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Hrtf({} Hz, blocks of {})", self.0.rate, self.0.block)
    }
}

impl Hrtf {
    /// Loads the library at `dll` and its built-in HRTF, for sound at `rate` worked on
    /// `block` frames at a time. An error says what is missing; the caller plays without.
    pub fn load(dll: &Path, rate: u32, block: usize) -> Result<Hrtf, String> {
        if !dll.is_file() {
            return Err(format!("{} is not there", dll.display()));
        }
        bound::load(dll, rate, block).map(Hrtf)
    }

    /// Frames in a block: every slice given to [`BinauralVoice::apply`] is this long.
    pub fn block(&self) -> usize {
        self.0.block
    }

    pub fn rate(&self) -> u32 {
        self.0.rate
    }
}

/// One voice's binaural effect: one channel in, two ears out, a block at a time. Made off
/// the audio thread; [`BinauralVoice::apply`] is the audio thread's and allocates nothing
/// [observed: Phase P, no allocation in 320,000 applies after an effect's first].
pub struct BinauralVoice(bound::Effect);

impl BinauralVoice {
    pub fn new(hrtf: &Hrtf) -> Result<BinauralVoice, String> {
        bound::Effect::new(&hrtf.0).map(BinauralVoice)
    }

    /// One block: `input` heard from `direction` (a unit vector from the listener to the
    /// source in the listener's own frame: x right, y up, -z ahead) into the two ears.
    /// Every slice is one block long.
    pub fn apply(&mut self, direction: [f32; 3], interpolation: Interpolation, input: &[f32], left: &mut [f32], right: &mut [f32]) {
        self.0.apply(direction, interpolation, input, left, right);
    }

    /// Frames the effect still sounds after its input has ended.
    pub fn tail(&self) -> usize {
        self.0.tail()
    }
}

/// Triangles for [`DirectScene::add_mesh`], metres: each triangle names three vertices
/// and one of `transmission`, the share of a sound's low, middle and high band (under
/// 800 Hz, to 8 kHz, above) that a surface of that kind lets through.
#[derive(Clone, Copy, Debug)]
pub struct MeshData<'a> {
    pub vertices: &'a [[f32; 3]],
    pub triangles: &'a [[u32; 3]],
    pub material_of: &'a [u32],
    pub transmission: &'a [[f32; 3]],
}

/// A sound for [`DirectScene::run`]: where it is and how big it is taken to be (metres;
/// the bigger, the longer its way from in view to hidden).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SourceAt {
    pub at: [f32; 3],
    pub radius: f32,
}

/// What [`DirectScene::run`] found of one sound.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blocked {
    /// The share of the sound the listener has in view (1: all of it).
    pub open: f32,
    /// What the surfaces in the way let through of the low, middle and high band.
    pub through: [f32; 3],
}

/// The shapes round the listener and what they hide (module notes). Made and used off
/// the audio thread, by one thread at a time.
pub struct DirectScene(bound::Scene);

impl DirectScene {
    /// A scene with nothing in it, for up to `max_sources` sounds at once, each looked
    /// at along `samples` lines.
    pub fn new(hrtf: &Hrtf, max_sources: usize, samples: usize) -> Result<DirectScene, String> {
        bound::Scene::new(&hrtf.0, max_sources, samples).map(DirectScene)
    }

    /// Adds triangles; the number to take them out by. Refused when a triangle names a
    /// vertex or a material that is not there, or there is nothing to add.
    pub fn add_mesh(&mut self, mesh: &MeshData) -> Result<usize, String> {
        let (v, m) = (mesh.vertices.len(), mesh.transmission.len());
        if mesh.triangles.is_empty() || mesh.material_of.len() != mesh.triangles.len() || v > i32::MAX as usize {
            return Err("an empty or uneven mesh".to_string());
        }
        if mesh.triangles.iter().flatten().any(|&i| i as usize >= v) || mesh.material_of.iter().any(|&i| i as usize >= m) {
            return Err("a triangle names a vertex or a material that is not there".to_string());
        }
        if mesh.vertices.iter().flatten().any(|c| !c.is_finite()) {
            return Err("a vertex is not a number".to_string());
        }
        self.0.add_mesh(mesh)
    }

    pub fn remove_mesh(&mut self, id: usize) {
        self.0.remove_mesh(id);
    }

    /// A mesh of the scene as the library's own bytes (its triangles, their materials and
    /// what it built to look through them), for [`DirectScene::load_mesh`] in a later
    /// run. `None`: no such mesh, or the library gave nothing.
    pub fn save_mesh(&mut self, id: usize) -> Option<Vec<u8>> {
        self.0.save_mesh(id)
    }

    /// Adds a mesh from [`DirectScene::save_mesh`]'s bytes; its number. The bytes are the
    /// library's to judge: the caller keeps them apart by what they were made from and
    /// checks them whole (a hash) before they come here.
    pub fn load_mesh(&mut self, bytes: &[u8]) -> Result<usize, String> {
        if bytes.is_empty() {
            return Err("no bytes".to_string());
        }
        self.0.load_mesh(bytes)
    }

    /// What of each of `sources` the listener at `listener` has in view, in their order
    /// (as many as the scene was made for). Changes to the meshes are taken up first.
    pub fn run(&mut self, listener: [f32; 3], sources: &[SourceAt], out: &mut Vec<Blocked>) {
        self.0.run(listener, sources, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With the library named in `NVF_PHONON`: a sound behind a wall is hidden and comes
    /// through by the wall's material; one beside the wall's edge is half in view; with
    /// the wall taken out it is in plain view.
    #[test]
    fn with_the_library_a_wall_hides_a_sound_and_an_edge_half_hides_it() {
        let Some(dll) = std::env::var_os(LIBRARY_ENV).map(PathBuf::from).filter(|p| p.is_file()) else { return };
        let hrtf = Hrtf::load(&dll, 48_000, 256).unwrap();
        let mut scene = DirectScene::new(&hrtf, 8, 64).unwrap();
        // A wall across +y at y = 5, from x = -10 to x = 0, 6 high.
        let vertices = [[-10.0, 5.0, -3.0], [0.0, 5.0, -3.0], [0.0, 5.0, 3.0], [-10.0, 5.0, 3.0]];
        let wall = MeshData { vertices: &vertices, triangles: &[[0, 1, 2], [0, 2, 3]], material_of: &[0, 0], transmission: &[[0.3, 0.2, 0.1]] };
        assert!(scene.add_mesh(&MeshData { triangles: &[[0, 1, 7]], material_of: &[0], ..wall }).is_err());
        assert!(scene.add_mesh(&MeshData { material_of: &[0, 3], ..wall }).is_err());
        let id = scene.add_mesh(&wall).unwrap();
        let sources = [SourceAt { at: [-5.0, 10.0, 0.0], radius: 1.0 }, SourceAt { at: [0.0, 10.0, 0.0], radius: 1.0 }, SourceAt { at: [5.0, 10.0, 0.0], radius: 1.0 }];
        let mut out = Vec::new();
        scene.run([0.0, 0.0, 0.0], &sources, &mut out);
        let [behind, edge, clear] = out[..] else { panic!("{out:?}") };
        assert!(behind.open < 0.05, "{behind:?}");
        for (got, want) in behind.through.iter().zip([0.3, 0.2, 0.1]) {
            assert!((got - want).abs() < 0.02, "{behind:?}");
        }
        assert!(edge.open > 0.2 && edge.open < 0.8, "half in view: {edge:?}");
        assert!(clear.open > 0.95, "{clear:?}");
        let saved = scene.save_mesh(id).expect("the wall as bytes");
        scene.remove_mesh(id);
        scene.remove_mesh(id);
        assert!(scene.save_mesh(id).is_none());
        scene.run([0.0, 0.0, 0.0], &sources[..1], &mut out);
        assert!(out.len() == 1 && out[0].open > 0.95, "{out:?}");
        // The wall from its saved bytes hides and lets through as the wall made did.
        let again = scene.load_mesh(&saved).unwrap();
        scene.run([0.0, 0.0, 0.0], &sources, &mut out);
        assert!(out[0].open < 0.05 && (out[0].through[1] - 0.2).abs() < 0.02 && out[2].open > 0.95, "{out:?}");
        scene.remove_mesh(again);
        // More sounds than the scene was made for: the first of them.
        let many = [sources[2]; 12];
        scene.run([0.0, 0.0, 0.0], &many, &mut out);
        assert_eq!(out.len(), 8);
    }

    #[test]
    fn a_missing_library_is_an_error_not_a_crash() {
        let e = Hrtf::load(Path::new("no-such-folder/phonon.dll"), 48_000, 256).unwrap_err();
        assert!(e.contains("not there"), "{e}");
    }

    /// With the library named in `NVF_PHONON` (a developer's machine): a sound from the
    /// right is louder in the right ear, and a block comes back finite. Without it the
    /// test has nothing to check.
    #[test]
    fn with_the_library_a_sound_from_the_right_is_louder_on_the_right() {
        let Some(dll) = std::env::var_os(LIBRARY_ENV).map(PathBuf::from).filter(|p| p.is_file()) else { return };
        let hrtf = Hrtf::load(&dll, 48_000, 256).unwrap();
        let mut voice = BinauralVoice::new(&hrtf).unwrap();
        let input: Vec<f32> = (0..256).map(|i| (i as f32 * 0.21).sin() * 0.4).collect();
        let (mut l, mut r) = (vec![0.0; 256], vec![0.0; 256]);
        let (mut el, mut er) = (0.0, 0.0);
        for _ in 0..8 {
            voice.apply([1.0, 0.0, 0.0], Interpolation::Bilinear, &input, &mut l, &mut r);
            assert!(l.iter().chain(&r).all(|s| s.is_finite()));
            el += l.iter().map(|s| s * s).sum::<f32>();
            er += r.iter().map(|s| s * s).sum::<f32>();
        }
        assert!(er > el * 1.5, "left {el} right {er}");
        assert!(voice.tail() <= 4096);
    }

    /// A measurement, not a check (`--ignored --nocapture`, the library in `NVF_PHONON`):
    /// what making and dropping an effect costs, which the main thread pays for every
    /// placed sound that starts.
    #[test]
    #[ignore = "a measurement"]
    fn what_an_effect_costs_to_make() {
        let Some(dll) = std::env::var_os(LIBRARY_ENV).map(PathBuf::from).filter(|p| p.is_file()) else { return };
        let hrtf = Hrtf::load(&dll, 48_000, 256).unwrap();
        let mut worst = std::time::Duration::ZERO;
        let started = std::time::Instant::now();
        for _ in 0..2000 {
            let one = std::time::Instant::now();
            drop(BinauralVoice::new(&hrtf).unwrap());
            worst = worst.max(one.elapsed());
        }
        println!("effect made and dropped: {:.1} us each, the worst {:.1} us", started.elapsed().as_secs_f64() / 2000.0 * 1e6, worst.as_secs_f64() * 1e6);
    }
}
