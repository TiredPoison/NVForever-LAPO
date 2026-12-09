//! The Steam Audio C API, as much of it as the binaural effect and the direct simulation
//! (a scene of static meshes, a simulator, its sources) need, loaded at run
//! time from `phonon.dll`. Written from the SDK's own header (`include/phonon.h`,
//! Steam Audio 4.8.1): every struct below has the header's fields in the header's order.
//! Nothing outside `crate::acoustics` sees this module.
//!
//! `IPLCALL` is `__stdcall` on Windows (the C convention on x64): `extern "system"`.

#![allow(non_snake_case)]

use std::ffi::{c_char, c_void, OsStr};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

/// `STEAMAUDIO_VERSION` for 4.8.1 (`phonon_version.h`).
pub const VERSION: u32 = (4 << 16) | (8 << 8) | 1;

pub const STATUS_SUCCESS: i32 = 0;
/// `IPL_SIMDLEVEL_AVX2`.
pub const SIMD_AVX2: i32 = 3;
pub const HRTFTYPE_DEFAULT: i32 = 0;
pub const HRTFNORM_NONE: i32 = 0;
pub const INTERP_NEAREST: i32 = 0;
pub const INTERP_BILINEAR: i32 = 1;

pub type Handle = *mut c_void;
pub type LogFn = unsafe extern "system" fn(level: i32, message: *const c_char);
pub type AllocFn = unsafe extern "system" fn(size: usize, alignment: usize) -> *mut c_void;
pub type FreeFn = unsafe extern "system" fn(block: *mut c_void);

#[repr(C)]
pub struct ContextSettings {
    pub version: u32,
    pub log_callback: Option<LogFn>,
    pub allocate_callback: Option<AllocFn>,
    pub free_callback: Option<FreeFn>,
    pub simd_level: i32,
    pub flags: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Vector3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

#[repr(C)]
pub struct AudioSettings {
    pub sampling_rate: i32,
    pub frame_size: i32,
}

#[repr(C)]
pub struct AudioBuffer {
    pub num_channels: i32,
    pub num_samples: i32,
    pub data: *mut *mut f32,
}

#[repr(C)]
pub struct HrtfSettings {
    pub kind: i32,
    pub sofa_file_name: *const c_char,
    pub sofa_data: *const u8,
    pub sofa_data_size: i32,
    pub volume: f32,
    pub norm_type: i32,
}

#[repr(C)]
pub struct BinauralEffectSettings {
    pub hrtf: Handle,
}

#[repr(C)]
pub struct BinauralEffectParams {
    pub direction: Vector3,
    pub interpolation: i32,
    pub spatial_blend: f32,
    pub hrtf: Handle,
    pub peak_delays: *mut f32,
}

/// `IPL_SCENETYPE_DEFAULT`: the library's own ray tracer.
pub const SCENETYPE_DEFAULT: i32 = 0;
/// `IPL_SIMULATIONFLAGS_DIRECT`.
pub const SIMULATION_DIRECT: i32 = 1;
/// `IPL_DIRECTSIMULATIONFLAGS_OCCLUSION | IPL_DIRECTSIMULATIONFLAGS_TRANSMISSION`.
pub const DIRECT_OCCLUSION_TRANSMISSION: i32 = (1 << 3) | (1 << 4);
/// `IPL_OCCLUSIONTYPE_VOLUMETRIC`.
pub const OCCLUSION_VOLUMETRIC: i32 = 1;
/// `IPL_NUM_BANDS`.
pub const BANDS: usize = 3;

type Callback = *const c_void;

#[repr(C)]
pub struct SceneSettings {
    pub kind: i32,
    pub closest_hit_callback: Callback,
    pub any_hit_callback: Callback,
    pub batched_closest_hit_callback: Callback,
    pub batched_any_hit_callback: Callback,
    pub user_data: *mut c_void,
    pub embree_device: Handle,
    pub radeon_rays_device: Handle,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Triangle {
    pub indices: [i32; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Material {
    pub absorption: [f32; BANDS],
    pub scattering: f32,
    pub transmission: [f32; BANDS],
}

#[repr(C)]
pub struct StaticMeshSettings {
    pub num_vertices: i32,
    pub num_triangles: i32,
    pub num_materials: i32,
    pub vertices: *mut Vector3,
    pub triangles: *mut Triangle,
    pub material_indices: *mut i32,
    pub materials: *mut Material,
}

#[repr(C)]
pub struct SimulationSettings {
    pub flags: i32,
    pub scene_type: i32,
    pub reflection_type: i32,
    pub max_num_occlusion_samples: i32,
    pub max_num_rays: i32,
    pub num_diffuse_samples: i32,
    pub max_duration: f32,
    pub max_order: i32,
    pub max_num_sources: i32,
    pub num_threads: i32,
    pub ray_batch_size: i32,
    pub num_vis_samples: i32,
    pub sampling_rate: i32,
    pub frame_size: i32,
    pub open_cl_device: Handle,
    pub radeon_rays_device: Handle,
    pub tan_device: Handle,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CoordinateSpace3 {
    pub right: Vector3,
    pub up: Vector3,
    pub ahead: Vector3,
    pub origin: Vector3,
}

#[repr(C)]
pub struct DistanceAttenuationModel {
    pub kind: i32,
    pub min_distance: f32,
    pub callback: Callback,
    pub user_data: *mut c_void,
    pub dirty: i32,
}

#[repr(C)]
pub struct AirAbsorptionModel {
    pub kind: i32,
    pub coefficients: [f32; BANDS],
    pub callback: Callback,
    pub user_data: *mut c_void,
    pub dirty: i32,
}

#[repr(C)]
pub struct Directivity {
    pub dipole_weight: f32,
    pub dipole_power: f32,
    pub callback: Callback,
    pub user_data: *mut c_void,
}

#[repr(C)]
pub struct Sphere {
    pub center: Vector3,
    pub radius: f32,
}

#[repr(C)]
pub struct BakedDataIdentifier {
    pub kind: i32,
    pub variation: i32,
    pub endpoint_influence: Sphere,
}

#[repr(C)]
pub struct SimulationInputs {
    pub flags: i32,
    pub direct_flags: i32,
    pub source: CoordinateSpace3,
    pub distance_attenuation_model: DistanceAttenuationModel,
    pub air_absorption_model: AirAbsorptionModel,
    pub directivity: Directivity,
    pub occlusion_type: i32,
    pub occlusion_radius: f32,
    pub num_occlusion_samples: i32,
    pub reverb_scale: [f32; BANDS],
    pub hybrid_reverb_transition_time: f32,
    pub hybrid_reverb_overlap_percent: f32,
    pub baked: i32,
    pub baked_data_identifier: BakedDataIdentifier,
    pub pathing_probes: Handle,
    pub vis_radius: f32,
    pub vis_threshold: f32,
    pub vis_range: f32,
    pub pathing_order: i32,
    pub enable_validation: i32,
    pub find_alternate_paths: i32,
    pub num_transmission_rays: i32,
    pub deviation_model: *mut c_void,
}

#[repr(C)]
pub struct SimulationSharedInputs {
    pub listener: CoordinateSpace3,
    pub num_rays: i32,
    pub num_bounces: i32,
    pub duration: f32,
    pub order: i32,
    pub irradiance_min_distance: f32,
    pub pathing_vis_callback: Callback,
    pub pathing_user_data: *mut c_void,
}

#[repr(C)]
pub struct DirectEffectParams {
    pub flags: i32,
    pub transmission_type: i32,
    pub distance_attenuation: f32,
    pub air_absorption: [f32; BANDS],
    pub directivity: f32,
    pub occlusion: f32,
    pub transmission: [f32; BANDS],
}

#[repr(C)]
pub struct ReflectionEffectParams {
    pub kind: i32,
    pub ir: Handle,
    pub reverb_times: [f32; BANDS],
    pub eq: [f32; BANDS],
    pub delay: i32,
    pub num_channels: i32,
    pub ir_size: i32,
    pub tan_device: Handle,
    pub tan_slot: i32,
}

#[repr(C)]
pub struct PathEffectParams {
    pub eq_coeffs: [f32; BANDS],
    pub sh_coeffs: *mut f32,
    pub order: i32,
    pub binaural: i32,
    pub hrtf: Handle,
    pub listener: CoordinateSpace3,
    pub normalize_eq: i32,
}

#[repr(C)]
pub struct SimulationOutputs {
    pub direct: DirectEffectParams,
    pub reflections: ReflectionEffectParams,
    pub pathing: PathEffectParams,
}

#[repr(C)]
pub struct SourceSettings {
    pub flags: i32,
}

/// The functions the binding calls, found in the loaded library.
/// `IPLSerializedObjectSettings`: the bytes a serialized object starts with (none: empty).
#[repr(C)]
pub struct SerializedObjectSettings {
    pub data: *mut u8,
    pub size: usize,
}

pub struct Api {
    pub iplSerializedObjectCreate: unsafe extern "system" fn(Handle, *mut SerializedObjectSettings, *mut Handle) -> i32,
    pub iplSerializedObjectRelease: unsafe extern "system" fn(*mut Handle),
    pub iplSerializedObjectGetSize: unsafe extern "system" fn(Handle) -> usize,
    pub iplSerializedObjectGetData: unsafe extern "system" fn(Handle) -> *mut u8,
    pub iplStaticMeshSave: unsafe extern "system" fn(Handle, Handle),
    pub iplStaticMeshLoad: unsafe extern "system" fn(Handle, Handle, *mut c_void, *mut c_void, *mut Handle) -> i32,
    pub iplSceneCreate: unsafe extern "system" fn(Handle, *mut SceneSettings, *mut Handle) -> i32,
    pub iplSceneRelease: unsafe extern "system" fn(*mut Handle),
    pub iplSceneCommit: unsafe extern "system" fn(Handle),
    pub iplStaticMeshCreate: unsafe extern "system" fn(Handle, *mut StaticMeshSettings, *mut Handle) -> i32,
    pub iplStaticMeshRelease: unsafe extern "system" fn(*mut Handle),
    pub iplStaticMeshAdd: unsafe extern "system" fn(Handle, Handle),
    pub iplStaticMeshRemove: unsafe extern "system" fn(Handle, Handle),
    pub iplSimulatorCreate: unsafe extern "system" fn(Handle, *mut SimulationSettings, *mut Handle) -> i32,
    pub iplSimulatorRelease: unsafe extern "system" fn(*mut Handle),
    pub iplSimulatorSetScene: unsafe extern "system" fn(Handle, Handle),
    pub iplSimulatorCommit: unsafe extern "system" fn(Handle),
    pub iplSimulatorSetSharedInputs: unsafe extern "system" fn(Handle, i32, *mut SimulationSharedInputs),
    pub iplSimulatorRunDirect: unsafe extern "system" fn(Handle),
    pub iplSourceCreate: unsafe extern "system" fn(Handle, *mut SourceSettings, *mut Handle) -> i32,
    pub iplSourceRelease: unsafe extern "system" fn(*mut Handle),
    pub iplSourceAdd: unsafe extern "system" fn(Handle, Handle),
    pub iplSourceRemove: unsafe extern "system" fn(Handle, Handle),
    pub iplSourceSetInputs: unsafe extern "system" fn(Handle, i32, *mut SimulationInputs),
    pub iplSourceGetOutputs: unsafe extern "system" fn(Handle, i32, *mut SimulationOutputs),
    pub iplContextCreate: unsafe extern "system" fn(*mut ContextSettings, *mut Handle) -> i32,
    pub iplContextRelease: unsafe extern "system" fn(*mut Handle),
    pub iplHRTFCreate: unsafe extern "system" fn(Handle, *mut AudioSettings, *mut HrtfSettings, *mut Handle) -> i32,
    pub iplHRTFRelease: unsafe extern "system" fn(*mut Handle),
    pub iplBinauralEffectCreate: unsafe extern "system" fn(Handle, *mut AudioSettings, *mut BinauralEffectSettings, *mut Handle) -> i32,
    pub iplBinauralEffectRelease: unsafe extern "system" fn(*mut Handle),
    pub iplBinauralEffectApply: unsafe extern "system" fn(Handle, *mut BinauralEffectParams, *mut AudioBuffer, *mut AudioBuffer) -> i32,
    pub iplBinauralEffectGetTailSize: unsafe extern "system" fn(Handle) -> i32,
}

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    fn GetLastError() -> u32;
}

impl Api {
    /// Loads the library at `path` and finds every function; an error names what is
    /// missing. The library stays loaded for the run.
    // The target of each transmute is the field's own type, written once in `Api`.
    #[allow(clippy::missing_transmute_annotations)]
    pub fn load(path: &Path) -> Result<Api, String> {
        let wide: Vec<u16> = OsStr::new(path).encode_wide().chain([0]).collect();
        // SAFETY: `wide` is a NUL-terminated path that lives through the call.
        let module = unsafe { LoadLibraryW(wide.as_ptr()) };
        if module.is_null() {
            // SAFETY: no arguments; reads the calling thread's last error.
            return Err(format!("{} not loaded (Windows error {})", path.display(), unsafe { GetLastError() }));
        }
        macro_rules! find {
            ($name:ident) => {{
                // SAFETY: `module` is a loaded library and the name is NUL-terminated.
                let p = unsafe { GetProcAddress(module, concat!(stringify!($name), "\0").as_ptr().cast()) };
                if p.is_null() {
                    return Err(format!("{}: no function {}", path.display(), stringify!($name)));
                }
                // SAFETY: the function's signature is the header's (module notes).
                unsafe { std::mem::transmute::<*mut c_void, _>(p) }
            }};
        }
        Ok(Api {
            iplSerializedObjectCreate: find!(iplSerializedObjectCreate),
            iplSerializedObjectRelease: find!(iplSerializedObjectRelease),
            iplSerializedObjectGetSize: find!(iplSerializedObjectGetSize),
            iplSerializedObjectGetData: find!(iplSerializedObjectGetData),
            iplStaticMeshSave: find!(iplStaticMeshSave),
            iplStaticMeshLoad: find!(iplStaticMeshLoad),
            iplSceneCreate: find!(iplSceneCreate),
            iplSceneRelease: find!(iplSceneRelease),
            iplSceneCommit: find!(iplSceneCommit),
            iplStaticMeshCreate: find!(iplStaticMeshCreate),
            iplStaticMeshRelease: find!(iplStaticMeshRelease),
            iplStaticMeshAdd: find!(iplStaticMeshAdd),
            iplStaticMeshRemove: find!(iplStaticMeshRemove),
            iplSimulatorCreate: find!(iplSimulatorCreate),
            iplSimulatorRelease: find!(iplSimulatorRelease),
            iplSimulatorSetScene: find!(iplSimulatorSetScene),
            iplSimulatorCommit: find!(iplSimulatorCommit),
            iplSimulatorSetSharedInputs: find!(iplSimulatorSetSharedInputs),
            iplSimulatorRunDirect: find!(iplSimulatorRunDirect),
            iplSourceCreate: find!(iplSourceCreate),
            iplSourceRelease: find!(iplSourceRelease),
            iplSourceAdd: find!(iplSourceAdd),
            iplSourceRemove: find!(iplSourceRemove),
            iplSourceSetInputs: find!(iplSourceSetInputs),
            iplSourceGetOutputs: find!(iplSourceGetOutputs),
            iplContextCreate: find!(iplContextCreate),
            iplContextRelease: find!(iplContextRelease),
            iplHRTFCreate: find!(iplHRTFCreate),
            iplHRTFRelease: find!(iplHRTFRelease),
            iplBinauralEffectCreate: find!(iplBinauralEffectCreate),
            iplBinauralEffectRelease: find!(iplBinauralEffectRelease),
            iplBinauralEffectApply: find!(iplBinauralEffectApply),
            iplBinauralEffectGetTailSize: find!(iplBinauralEffectGetTailSize),
        })
    }
}
