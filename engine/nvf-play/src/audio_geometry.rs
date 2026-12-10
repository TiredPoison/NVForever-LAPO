//! The shape of the world for the advanced renderer's "World geometry" row: the still
//! collision round the listener as an acoustic scene on a thread of its own, which works
//! out how much of each sound the listener has in view and what the surfaces in the way
//! let through [design: the advanced audio proposal, tier 2's direct path (6.2 to 6.6);
//! believable before exact].
//!
//! What it adds to the rays of `crate::audio_occlusion`: a sound has a size
//! ([`SOURCE_RADIUS`]) and is looked at along [`SAMPLES`] lines, so one half behind a
//! pillar or a door frame is half heard and fades as it goes behind, where a ray says in
//! view or not; and what comes through is worked out through up to three surfaces, not
//! the first one.
//!
//! - **What it does not replace.** The rays still run: where a blocked sound is heard
//!   from (the edge, the opening) is theirs, and they answer for every sound this module
//!   does not (too far, the scene not ready, the library not there, the row off).
//! - **Geometry: made where a cell is prepared** ([`feed`], `fnv_phys::soup`). While
//!   the row is on, physics makes each reference's still collision and each cell's ground
//!   as triangles on its loader thread, with the shapes, and lists what came into the
//!   world and went out of it; this module takes that list each frame. Nothing is copied
//!   out of the running world, but once when the row is switched on with cells already
//!   loaded. (The first build copied colliders from the world a few a frame and built a
//!   square again for every one that arrived: a run's log had single builds of 3 to 10 s
//!   on the thread and, in a room, 30 answers in four minutes; the owner's playtest of
//!   2026-12-09.)
//! - **Squares** ([`CHUNK`]): the triangles go to the thread a square of the world at a
//!   time, a mesh each, in a fixed order (so the same place gives the same mesh, which
//!   the cache below needs), the squares nearest the listener first, at most
//!   [`CHUNKS_A_FRAME`] a frame. A cell arrives whole in one frame, so its square is
//!   built once for it.
//! - **Doors** ([`Geometry::movers`]): a reference's keyframed bodies (a door's leaf, a
//!   gate) are meshes of their own, small ones. One that moves or stops being solid is
//!   taken out at once (a swinging door hides nothing, as physics has it) and put back
//!   where it is once it has been still for [`MOVER_REST`].
//! - **Ready** ([`Geometry::ready`]): the scene answers once the thread has everything
//!   it was sent for the squares at and next to the listener; until then nothing is
//!   answered (an empty scene would call every sound clear) and the rays do.
//! - **Sounds.** The [`SOURCES`] nearest within [`USE`] of the eye, each moved toward the
//!   listener as a ray stops short (`audio_occlusion::reach`), so the thing a sound
//!   comes from does not hide it.
//! - **The thread** ([`run`]) builds what it was sent for at most [`BUILD_BUDGET`] a
//!   turn (the newest of a square only), then works out the newest frame, at most every
//!   [`TICK`]; `audio_occlusion::occlude` tells the voices. It reads nothing of the game
//!   but what it was sent.
//! - **On disk** (the "Geometry cache" row, [`Cache`]): a square's mesh as the library
//!   saves it, named by a hash of what it was made from, in `<cache>\acoustics` of the
//!   run's home, so a place seen before is read and not built. Each file carries a hash
//!   of its bytes and is not given to the library unless it matches. Deflated; written
//!   only once a square has stood [`SETTLED`] (not for every cell that arrives in it)
//!   and has [`CACHE_LEAST`] triangles. Kept to [`CACHE_MOST`]: the oldest go first;
//!   the row's Clear deletes all of it ([`clear_cache`]). Never in the game's folder
//!   (`fnv_install::guard_write`); it is made from the game's data, so it stays on the
//!   player's machine like the other caches.
//! - **Materials** ([`materials`]): `audio_occlusion::MATERIALS`, the same table the rays
//!   use, as three bands; with "Wall materials" off every surface is its `WALL`.
//! - Nothing here feeds the game: not detection, not what an actor hears.
//!
//! An exit line: `audio geometry: …`.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bevy::prelude::*;
use fnv_phys::soup::{Soup, SoupEvent, SoupWant};

use crate::acoustics::{Blocked, DirectScene, Hrtf, MeshData, SourceAt};
use crate::audio_occlusion::{self, Blockable, HILL, MATERIALS, OPEN, WALL};
use crate::audio_stage::{Acoustics, Stage, StageKind};
use crate::player::Player;
use crate::sfx::{SecondListener, SoundAt};

/// Within how far of the eye a sound is answered by the scene, and a door is in it
/// (game units, about 100 and 130 m).
pub const USE: f32 = 7000.0;
pub const REACH: f32 = 9000.0;

/// The side of a square of the world that is one mesh (an exterior cell's).
pub const CHUNK: f32 = 4096.0;

/// Squares sent to the thread a frame.
pub const CHUNKS_A_FRAME: usize = 4;

/// A reference with no side this long is not a wall (a metre).
pub const SMALL: f32 = 70.0;

/// The most sounds answered at once, and the lines each is looked at along.
pub const SOURCES: usize = 64;
pub const SAMPLES: usize = 32;

/// How big a sound is taken to be (game units, a metre): the wider, the longer the fade
/// past an edge [design, to be tuned by ear].
pub const SOURCE_RADIUS: f32 = 70.0;

/// The least time between two runs of the simulation, and the most of a turn spent
/// building meshes before the sounds are answered again (one mesh is always built).
pub const TICK: Duration = Duration::from_millis(33);
pub const BUILD_BUDGET: Duration = Duration::from_millis(8);

/// How long a door has been still before it is put back in the scene.
pub const MOVER_REST: Duration = Duration::from_millis(150);

/// A sound this much in view is clear.
pub const CLEAR: f32 = 0.97;

/// The most the meshes kept on disk may take (bytes); over it the oldest are deleted
/// down to three quarters of it.
pub const CACHE_MOST: u64 = 256 * 1024 * 1024;
/// A square of fewer triangles is not kept on disk: it is built in less time than a file
/// is read [design; [observed] in the run of 2026-12-10 a third of the files were under
/// 20 KB].
pub const CACHE_LEAST: usize = 2000;
/// How long a square's mesh has stood unchanged before it is kept on disk [design:
/// [observed] in the runs of 2026-12-09 and 10, 391 files for some 60 squares, since a
/// square was written again for every cell that arrived in it].
pub const SETTLED: Duration = Duration::from_secs(20);

/// The middles of the low and the middle band the library works in (Hz), for going
/// between a level and cutoff and three bands.
const LOW: f32 = 400.0;
const MID: f32 = 2500.0;
const HIGH: f32 = 12_000.0;

const METRES: f32 = 1.0 / crate::sfx::UNITS_PER_METRE;

/// A one-pole low-pass's level at `f` with its cutoff at `cutoff`.
fn pole(f: f32, cutoff: f32) -> f32 {
    1.0 / (1.0 + (f / cutoff.max(1.0)).powi(2)).sqrt()
}

/// A level and cutoff (`audio_occlusion`'s terms) as what gets through in three bands.
pub fn bands((gain, cutoff): (f32, f32)) -> [f32; 3] {
    [LOW, MID, HIGH].map(|f| (gain * pole(f, cutoff)).clamp(0.0, 1.0))
}

/// The material numbers of the scene's triangles: the 32 Havok codes, then the ground,
/// then a surface of no known material.
pub const GROUND: u32 = 32;
pub const UNKNOWN: u32 = 33;

pub fn materials() -> Vec<[f32; 3]> {
    MATERIALS.iter().copied().chain([HILL, WALL]).map(bands).collect()
}

/// What a voice is told of a sound the scene found `found` of: `None` in plain view, else
/// its level and cutoff. With `by_material` off every surface is a plain wall.
pub fn heard(found: Blocked, by_material: bool) -> Option<(f32, f32)> {
    let open = if found.open.is_finite() { found.open.clamp(0.0, 1.0) } else { 1.0 };
    if open >= CLEAR {
        return None;
    }
    let through = if by_material { found.through.map(|t| if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 }) } else { bands(WALL) };
    let [low, mid, _] = through.map(|t| open + (1.0 - open) * t);
    // The cutoff whose low-pass has the middle band this far under the low one.
    let r = (mid / low.max(1e-6)).clamp(0.0, 1.0);
    let cutoff = if r >= 0.999 {
        OPEN
    } else {
        let x = (1.0 - r * r) / (r * r * MID * MID - LOW * LOW);
        if x > 0.0 { (1.0 / x.sqrt()).clamp(300.0, OPEN) } else { 300.0 }
    };
    Some(((low / pole(LOW, cutoff)).clamp(0.0, 1.0), cutoff))
}

/// The square of the world a point is in.
pub fn chunk_of(p: [f32; 3]) -> (i32, i32) {
    ((p[0] / CHUNK).floor() as i32, (p[1] / CHUNK).floor() as i32)
}

/// Shapes as one mesh in metres: vertices, triangles, each triangle's material number.
pub fn merged(soups: &[Arc<Soup>]) -> (Vec<[f32; 3]>, Vec<[u32; 3]>, Vec<u32>) {
    let (mut vertices, mut triangles, mut material_of) = (Vec::new(), Vec::new(), Vec::new());
    for s in soups {
        let base = vertices.len() as u32;
        vertices.extend(s.vertices.iter().map(|v| v.map(|c| c * METRES)));
        triangles.extend(s.triangles.iter().map(|t| t.map(|i| i + base)));
        material_of.extend(s.materials.iter().map(|m| match m {
            Some(code) => code % 32,
            None if s.terrain => GROUND,
            None => UNKNOWN,
        }));
    }
    (vertices, triangles, material_of)
}

/// The triangles physics is asked for: what the rays stop at, less the small.
pub fn want() -> SoupWant {
    SoupWant { exclude: audio_occlusion::acoustic_filter().exclude_layers, least: SMALL }
}

/// A mesh of the scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum MeshKey {
    Square((i32, i32)),
    /// A reference's keyframed bodies.
    Mover(u32),
}

/// What a square is made of, in the order its mesh is made in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Part {
    Ground((i32, i32)),
    Ref(u32),
}

enum Msg {
    /// A mesh's shapes now (none: nothing there).
    Set(MeshKey, Vec<Arc<Soup>>),
    Clear,
}

/// What the thread works one run out from.
struct Frame {
    /// Metres.
    listener: [f32; 3],
    by_material: bool,
    /// Each sound's entity and place (metres).
    sources: Vec<(u64, [f32; 3])>,
}

#[derive(Default)]
struct Shared {
    frame: Mutex<Option<Frame>>,
    heard: Mutex<HashMap<u64, Option<(f32, f32)>>>,
    /// Messages taken off the channel, and the squares among them not built yet.
    taken: AtomicU64,
    waiting: Mutex<HashSet<(i32, i32)>>,
    /// The "Geometry cache" row.
    cache: AtomicBool,
    failed: AtomicBool,
    runs: AtomicU64,
    micros: AtomicU64,
    worst_micros: AtomicU64,
    most_sounds: AtomicU64,
    squares: AtomicU64,
    movers: AtomicU64,
    triangles: AtomicU64,
    /// Meshes built and read from disk, and the time each took (µs: all, the slowest).
    built: AtomicU64,
    built_micros: AtomicU64,
    built_worst: AtomicU64,
    read: AtomicU64,
    read_micros: AtomicU64,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// FNV-1a over 32-bit words from `seed`.
fn fnv(seed: u64, words: impl Iterator<Item = u32>) -> u64 {
    words.fold(seed, |h, w| (h ^ u64::from(w)).wrapping_mul(0x0000_0100_0000_01b3))
}

/// The name a mesh is kept on disk by: two hashes of everything it is made from (the
/// table too, so a change of the materials' numbers is another mesh) and of
/// [`CACHE_FORMAT`].
pub fn mesh_name(vertices: &[[f32; 3]], triangles: &[[u32; 3]], material_of: &[u32], table: &[[f32; 3]]) -> String {
    let words = || {
        [CACHE_FORMAT, vertices.len() as u32, triangles.len() as u32, table.len() as u32]
            .into_iter()
            .chain(vertices.iter().flatten().map(|c| c.to_bits()))
            .chain(triangles.iter().flatten().copied())
            .chain(material_of.iter().copied())
            .chain(table.iter().flatten().map(|c| c.to_bits()))
    };
    format!("{:016x}{:016x}", fnv(0xcbf2_9ce4_8422_2325, words()), fnv(0x84222325_cbf29ce4, words()))
}

/// Raised when what a mesh on disk is made from, or its file, changes shape.
pub const CACHE_FORMAT: u32 = 1;
const CACHE_MAGIC: &[u8; 8] = b"NVFGEO02";
const CACHE_EXT: &str = "nvfgeo";

/// A file's bytes for the library's `payload`: a magic, the payload's hash and length,
/// the payload deflated ([observed] the library's bytes deflate to about a third).
pub fn framed(payload: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut out = Vec::with_capacity(payload.len() / 2 + 20);
    out.extend_from_slice(CACHE_MAGIC);
    out.extend_from_slice(&fnv(0xcbf2_9ce4_8422_2325, payload.iter().map(|&b| u32::from(b))).to_le_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    let mut deflate = flate2::write::DeflateEncoder::new(out, flate2::Compression::new(6));
    // Into a `Vec`: neither can fail.
    let _ = deflate.write_all(payload);
    deflate.finish().unwrap_or_default()
}

/// The payload of a file [`framed`] wrote, whole and unchanged; `None` for anything else.
pub fn unframed(file: &[u8]) -> Option<Vec<u8>> {
    use std::io::Read;
    let (head, deflated) = file.split_at_checked(20)?;
    let hash = u64::from_le_bytes(head[8..16].try_into().ok()?);
    let len = u32::from_le_bytes(head[16..].try_into().ok()?) as usize;
    if &head[..8] != CACHE_MAGIC || len == 0 || len as u64 > CACHE_MOST {
        return None;
    }
    let mut payload = Vec::with_capacity(len);
    // One byte past the length said, so a longer one is seen and not kept.
    flate2::read::DeflateDecoder::new(deflated).take(len as u64 + 1).read_to_end(&mut payload).ok()?;
    (payload.len() == len && hash == fnv(0xcbf2_9ce4_8422_2325, payload.iter().map(|&b| u32::from(b)))).then_some(payload)
}

/// Bytes the meshes on disk take now (the "Geometry cache" row shows it).
static CACHE_BYTES: AtomicU64 = AtomicU64::new(0);
static CACHE_SCANNED: std::sync::Once = std::sync::Once::new();

/// `<cache>\acoustics` of this run's home; `None` when this run keeps nothing (an
/// unattended run without a home of its own, as the other caches).
fn cache_dir() -> Option<PathBuf> {
    let unattended = std::env::vars_os().any(|(k, _)| k.to_str().is_some_and(crate::drives_run));
    let own_home = std::env::var_os(fnv_install::HOME_ENV).is_some_and(|h| !h.is_empty());
    if unattended && !own_home {
        return None;
    }
    Some(fnv_install::EngineHome::user()?.cache().join("acoustics"))
}

/// The meshes in `dir`: each file's path, size and age.
fn cache_files(dir: &Path) -> Vec<(PathBuf, u64, std::time::SystemTime)> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == CACHE_EXT))
        .filter_map(|e| e.metadata().ok().map(|m| (e.path(), m.len(), m.modified().unwrap_or(std::time::UNIX_EPOCH))))
        .collect()
}

/// Bytes the meshes on disk take (looked up once, then kept as files are written).
pub fn cache_bytes() -> u64 {
    CACHE_SCANNED.call_once(|| {
        if let Some(dir) = cache_dir() {
            CACHE_BYTES.store(cache_files(&dir).iter().map(|f| f.1).sum(), Ordering::Relaxed);
        }
    });
    CACHE_BYTES.load(Ordering::Relaxed)
}

/// The meshes on disk, as megabytes for the settings page.
pub fn cache_megabytes() -> String {
    let mb = cache_bytes() as f64 / (1024.0 * 1024.0);
    if mb > 0.0 && mb < 0.1 {
        "0.1 MB".to_string()
    } else {
        format!("{mb:.1} MB")
    }
}

/// Deletes every mesh on disk (the "Geometry cache" row's Clear); what the scene holds now
/// stays, and is kept again only as squares are built anew. How many files went.
pub fn clear_cache() -> usize {
    let Some(dir) = cache_dir() else { return 0 };
    let gone = cache_files(&dir).into_iter().filter(|(path, ..)| fnv_install::guard_write(path, None).is_ok() && std::fs::remove_file(path).is_ok()).count();
    cache_bytes();
    CACHE_BYTES.store(cache_files(&dir).iter().map(|f| f.1).sum(), Ordering::Relaxed);
    info!("audio geometry: {gone} meshes on disk deleted");
    gone
}

/// The thread's side of the meshes on disk.
struct Cache {
    dir: Option<PathBuf>,
    /// The fewest triangles a mesh kept has ([`CACHE_LEAST`]).
    least: usize,
}

impl Cache {
    /// Finds the folder and keeps it to [`CACHE_MOST`].
    fn open() -> Cache {
        let dir = cache_dir();
        if let Some(dir) = &dir {
            let mut files = cache_files(dir);
            // A file of an older kind is never read again: gone.
            files.retain(|(path, ..)| {
                use std::io::Read;
                let mut magic = [0u8; 8];
                let ours = std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut magic)).is_ok() && &magic == CACHE_MAGIC;
                ours || !(fnv_install::guard_write(path, None).is_ok() && std::fs::remove_file(path).is_ok())
            });
            let mut total: u64 = files.iter().map(|f| f.1).sum();
            if total > CACHE_MOST {
                files.sort_by_key(|f| f.2);
                for (path, size, _) in files {
                    if total <= CACHE_MOST / 4 * 3 {
                        break;
                    }
                    if fnv_install::guard_write(&path, None).is_ok() && std::fs::remove_file(&path).is_ok() {
                        total -= size;
                    }
                }
            }
            cache_bytes();
            CACHE_BYTES.store(total, Ordering::Relaxed);
        }
        Cache { dir, least: CACHE_LEAST }
    }

    fn path(&self, name: &str) -> Option<PathBuf> {
        Some(self.dir.as_ref()?.join(format!("{name}.{CACHE_EXT}")))
    }

    /// The library's bytes kept under `name`, when they are there and whole.
    fn read(&self, name: &str) -> Option<Vec<u8>> {
        let file = std::fs::read(self.path(name)?).ok()?;
        unframed(&file)
    }

    fn write(&self, name: &str, payload: &[u8]) {
        let Some(path) = self.path(name) else { return };
        let Some(dir) = path.parent() else { return };
        if fnv_install::guard_write(&path, None).is_err() || std::fs::create_dir_all(dir).is_err() {
            return;
        }
        let before = std::fs::metadata(&path).map_or(0, |m| m.len());
        // Whole or not at all: written beside it, then moved over.
        let part = path.with_extension("part");
        let bytes = framed(payload);
        if std::fs::write(&part, &bytes).is_ok() && std::fs::rename(&part, &path).is_ok() {
            cache_bytes();
            CACHE_BYTES.fetch_add(bytes.len() as u64, Ordering::Relaxed);
            CACHE_BYTES.fetch_sub(before.min(CACHE_BYTES.load(Ordering::Relaxed)), Ordering::Relaxed);
        } else {
            let _ = std::fs::remove_file(&part);
        }
    }
}

/// The meshes of the thread's scene.
struct Meshes {
    scene: DirectScene,
    table: Vec<[f32; 3]>,
    /// Each mesh's number in the scene and how many triangles it has.
    held: HashMap<MeshKey, (usize, u64)>,
    cache: Cache,
    /// The meshes built and not on disk yet: the name each is kept by, and since when
    /// it has stood ([`SETTLED`]).
    unsaved: HashMap<MeshKey, (String, Instant)>,
}

impl Meshes {
    /// `key` is `soups` now: read from disk when it was made before, else built (and
    /// kept on disk with the cache on).
    fn set(&mut self, key: MeshKey, soups: &[Arc<Soup>], shared: &Shared) {
        if let Some((id, _)) = self.held.remove(&key) {
            self.scene.remove_mesh(id);
        }
        self.unsaved.remove(&key);
        let (vertices, triangles, material_of) = merged(soups);
        if triangles.is_empty() {
            return;
        }
        let started = Instant::now();
        // A door's few triangles are quicker built than read.
        let name = (matches!(key, MeshKey::Square(_)) && triangles.len() >= self.cache.least && shared.cache.load(Ordering::Relaxed)).then(|| mesh_name(&vertices, &triangles, &material_of, &self.table));
        if let Some(id) = name.as_deref().and_then(|n| self.cache.read(n)).and_then(|bytes| self.scene.load_mesh(&bytes).ok()) {
            self.held.insert(key, (id, triangles.len() as u64));
            shared.read.fetch_add(1, Ordering::Relaxed);
            shared.read_micros.fetch_add(started.elapsed().as_micros() as u64, Ordering::Relaxed);
            return;
        }
        match self.scene.add_mesh(&MeshData { vertices: &vertices, triangles: &triangles, material_of: &material_of, transmission: &self.table }) {
            Ok(id) => {
                self.held.insert(key, (id, triangles.len() as u64));
                let took = started.elapsed().as_micros() as u64;
                shared.built.fetch_add(1, Ordering::Relaxed);
                shared.built_micros.fetch_add(took, Ordering::Relaxed);
                shared.built_worst.fetch_max(took, Ordering::Relaxed);
                if let Some(name) = name {
                    self.unsaved.insert(key, (name, Instant::now()));
                }
            }
            Err(why) => debug!("audio geometry: {key:?} left out: {why}"),
        }
    }

    /// Keeps on disk one mesh that has stood `settled` long, when there is one: a square
    /// still filling with cells is built again and again, and only what it comes to is
    /// worth a file.
    fn keep_one(&mut self, settled: Duration, shared: &Shared) {
        let Some(key) = self.unsaved.iter().find(|(_, (_, since))| since.elapsed() >= settled).map(|(k, _)| *k) else { return };
        let Some((name, _)) = self.unsaved.remove(&key) else { return };
        if !shared.cache.load(Ordering::Relaxed) {
            return;
        }
        if let Some(bytes) = self.held.get(&key).and_then(|&(id, _)| self.scene.save_mesh(id)) {
            self.cache.write(&name, &bytes);
        }
    }

    fn clear(&mut self) {
        for (_, (id, _)) in self.held.drain() {
            self.scene.remove_mesh(id);
        }
        self.unsaved.clear();
    }
}

/// The simulation thread: until the sender is dropped.
fn run(hrtf: Hrtf, msgs: Receiver<Msg>, shared: Arc<Shared>) {
    let scene = match DirectScene::new(&hrtf, SOURCES, SAMPLES) {
        Ok(scene) => scene,
        Err(why) => {
            warn!("audio geometry: no scene ({why}); the rays answer alone");
            shared.failed.store(true, Ordering::Relaxed);
            return;
        }
    };
    let mut meshes = Meshes { scene, table: materials(), held: HashMap::new(), cache: Cache::open(), unsaved: HashMap::new() };
    // What is still to build: the newest shapes of each mesh, in the order asked for.
    let mut pending: HashMap<MeshKey, Vec<Arc<Soup>>> = HashMap::new();
    let mut order: VecDeque<MeshKey> = VecDeque::new();
    let (mut sources, mut found) = (Vec::new(), Vec::new());
    loop {
        let started = Instant::now();
        let mut taken = 0;
        loop {
            match msgs.try_recv() {
                Ok(Msg::Set(key, soups)) => {
                    taken += 1;
                    if pending.insert(key, soups).is_none() {
                        order.push_back(key);
                    }
                }
                Ok(Msg::Clear) => {
                    taken += 1;
                    pending.clear();
                    order.clear();
                    meshes.clear();
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        // The squares waiting are told before the count that says they were taken, so
        // the main thread never sees "all taken, none waiting" in between.
        let waiting = |pending: &HashMap<MeshKey, Vec<Arc<Soup>>>| pending.keys().filter_map(|k| if let MeshKey::Square(at) = k { Some(*at) } else { None }).collect::<HashSet<_>>();
        *lock(&shared.waiting) = waiting(&pending);
        shared.taken.fetch_add(taken, Ordering::Release);
        while let Some(key) = order.pop_front() {
            if let Some(soups) = pending.remove(&key) {
                meshes.set(key, &soups, &shared);
            }
            if started.elapsed() >= BUILD_BUDGET {
                break;
            }
        }
        if order.is_empty() {
            meshes.keep_one(SETTLED, &shared);
        }
        *lock(&shared.waiting) = waiting(&pending);
        shared.squares.store(meshes.held.keys().filter(|k| matches!(k, MeshKey::Square(_))).count() as u64, Ordering::Relaxed);
        shared.movers.store(meshes.held.keys().filter(|k| matches!(k, MeshKey::Mover(_))).count() as u64, Ordering::Relaxed);
        shared.triangles.store(meshes.held.values().map(|m| m.1).sum(), Ordering::Relaxed);
        let frame = lock(&shared.frame).take();
        if let Some(frame) = frame {
            let began = Instant::now();
            sources.clear();
            sources.extend(frame.sources.iter().take(SOURCES).map(|&(_, at)| SourceAt { at, radius: SOURCE_RADIUS * METRES }));
            meshes.scene.run(frame.listener, &sources, &mut found);
            let now: HashMap<u64, Option<(f32, f32)>> = frame.sources.iter().zip(&found).map(|(&(id, _), &b)| (id, heard(b, frame.by_material))).collect();
            *lock(&shared.heard) = now;
            let took = began.elapsed().as_micros() as u64;
            shared.runs.fetch_add(1, Ordering::Relaxed);
            shared.micros.fetch_add(took, Ordering::Relaxed);
            shared.worst_micros.fetch_max(took, Ordering::Relaxed);
            shared.most_sounds.fetch_max(sources.len() as u64, Ordering::Relaxed);
        }
        // With meshes still to build the next turn starts at once.
        let rest = if order.is_empty() { TICK.saturating_sub(started.elapsed()) } else { Duration::ZERO };
        std::thread::sleep(rest.max(Duration::from_millis(1)));
    }
}

/// A reference's keyframed bodies as the scene has them.
struct Mover {
    /// `PhysWorld::keyframed_pose`'s number now, and since when it has been that.
    pose: u64,
    since: Instant,
    /// The number of the pose its mesh in the scene was made at (`None`: not in it).
    sent: Option<u64>,
}

struct Link {
    msgs: Sender<Msg>,
    shared: Arc<Shared>,
}

/// The acoustic scene's main-thread side: what physics has handed over, and what the
/// thread last found of each sound.
#[derive(Resource, Default)]
pub struct Geometry {
    library: Option<Hrtf>,
    link: Option<Link>,
    /// Physics is listing what comes and goes for us.
    feeding: bool,
    /// What is in the world: the square each is in, and its triangles.
    parts: HashMap<Part, ((i32, i32), Arc<Soup>)>,
    by_square: HashMap<(i32, i32), BTreeSet<Part>>,
    /// Squares changed since they were last sent.
    dirty: BTreeSet<(i32, i32)>,
    movers: HashMap<u32, Mover>,
    /// Messages sent to the thread.
    sent: u64,
    travel: u64,
    heard: HashMap<u64, Option<(f32, f32)>>,
    /// Shapes taken from physics, and doors put in the scene.
    taken: u64,
    doors: u64,
}

impl Geometry {
    /// The library the scene is made with (the stage's, `audio_stage::choose_stage`).
    pub fn set_library(&mut self, hrtf: Option<Hrtf>) {
        self.library = hrtf;
    }

    /// What the scene last found of the sound `entity` plays: `None` when it does not
    /// answer for it (the rays do), else what is in its way (`None`: nothing).
    pub fn of(&self, entity: Entity) -> Option<Option<(f32, f32)>> {
        self.heard.get(&entity.to_bits()).copied()
    }

    /// Whether the squares at and next to `eye` are all as the thread has them.
    fn near_is_built(&self, eye: [f32; 3], waiting: &HashSet<(i32, i32)>) -> bool {
        let here = chunk_of(eye);
        let near = |at: &(i32, i32)| (at.0 - here.0).abs() <= 1 && (at.1 - here.1).abs() <= 1;
        !self.dirty.iter().any(near) && !waiting.iter().any(near)
    }

    /// Answering at `eye`: the thread runs, something is in the scene, and it has built
    /// everything it was sent for the squares at and next to the listener.
    pub fn ready(&self, eye: [f32; 3]) -> bool {
        let Some(link) = &self.link else { return false };
        // The count first: see `run`.
        let all_taken = link.shared.taken.load(Ordering::Acquire) == self.sent;
        all_taken && !self.parts.is_empty() && self.near_is_built(eye, &lock(&link.shared.waiting))
    }

    fn put(&mut self, part: Part, soup: Option<Arc<Soup>>) {
        if let Some((old, _)) = self.parts.remove(&part) {
            if let Some(set) = self.by_square.get_mut(&old) {
                set.remove(&part);
                if set.is_empty() {
                    self.by_square.remove(&old);
                }
            }
            self.dirty.insert(old);
        }
        let Some((soup, (lo, hi))) = soup.and_then(|s| s.bounds().map(|b| (s, b))) else { return };
        let at = chunk_of(std::array::from_fn(|i| (lo[i] + hi[i]) * 0.5));
        self.parts.insert(part, (at, soup));
        self.by_square.entry(at).or_default().insert(part);
        self.dirty.insert(at);
        self.taken += 1;
    }

    /// Takes what physics listed, in its order.
    fn take(&mut self, events: Vec<SoupEvent>) {
        for e in events {
            match e {
                SoupEvent::Ref(id, soup) => self.put(Part::Ref(id), Some(soup)),
                SoupEvent::RefGone(id) => self.put(Part::Ref(id), None),
                SoupEvent::Terrain(grid, soup) => self.put(Part::Ground(grid), Some(soup)),
                SoupEvent::TerrainGone(grid) => self.put(Part::Ground(grid), None),
            }
        }
    }

    /// The dirty square nearest `eye`, taken off the list, with its shapes in their order.
    #[allow(clippy::type_complexity)]
    fn next_square(&mut self, eye: [f32; 3]) -> Option<((i32, i32), Vec<Arc<Soup>>)> {
        let here = chunk_of(eye);
        let at = *self.dirty.iter().min_by_key(|at| (at.0 - here.0).abs().max((at.1 - here.1).abs()))?;
        self.dirty.remove(&at);
        let soups = self.by_square.get(&at).into_iter().flatten().filter_map(|p| self.parts.get(p).map(|(_, s)| s.clone())).collect();
        Some((at, soups))
    }

    fn send(&mut self, msg: Msg) {
        if let Some(link) = &self.link {
            if link.msgs.send(msg).is_ok() {
                self.sent += 1;
            }
        }
    }

    /// Doors and gates: out of the scene while they move, back once still (module notes).
    fn follow_movers(&mut self, world: &fnv_phys::world::PhysWorld, eye: [f32; 3], now: Instant) {
        let want = want();
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for id in world.keyframed_refs() {
            let Some((pose, middle)) = world.keyframed_pose(id) else { continue };
            if (0..3).map(|i| (middle[i] - eye[i]).powi(2)).sum::<f32>() > REACH * REACH {
                continue;
            }
            seen.insert(id);
            let m = self.movers.entry(id).or_insert(Mover { pose, since: now - MOVER_REST, sent: None });
            if m.pose != pose {
                (m.pose, m.since) = (pose, now);
            }
            if m.sent == Some(pose) {
                continue;
            }
            if now.duration_since(m.since) >= MOVER_REST {
                // Still: where it is now. One that is not solid, or nobody's wall, is
                // told as nothing, once.
                m.sent = Some(pose);
                let soup = world.keyframed_soup(id, &want).map(Arc::new);
                self.doors += u64::from(soup.is_some());
                out.push(Msg::Set(MeshKey::Mover(id), soup.into_iter().collect()));
            } else if m.sent.take().is_some() {
                out.push(Msg::Set(MeshKey::Mover(id), Vec::new()));
            }
        }
        self.movers.retain(|id, m| {
            let keep = seen.contains(id);
            if !keep && m.sent.is_some() {
                out.push(Msg::Set(MeshKey::Mover(*id), Vec::new()));
            }
            keep
        });
        for msg in out {
            self.send(msg);
        }
    }

    /// Everything is forgotten and the thread's scene emptied.
    fn stop(&mut self) {
        if self.link.is_some() && (!self.parts.is_empty() || !self.movers.is_empty() || self.sent > 0) {
            self.send(Msg::Clear);
        }
        if let Some(link) = &self.link {
            *lock(&link.shared.frame) = None;
        }
        self.parts.clear();
        self.by_square.clear();
        self.dirty.clear();
        self.movers.clear();
        self.heard.clear();
    }

    pub fn line(&self) -> Option<String> {
        let s = &self.link.as_ref()?.shared;
        let n = |a: &AtomicU64| a.load(Ordering::Relaxed);
        let (runs, built, read) = (n(&s.runs), n(&s.built), n(&s.read));
        (runs > 0 || built + read > 0).then(|| {
            let each = |micros: u64, of: u64| if of > 0 { micros as f64 / of as f64 / 1e3 } else { 0.0 };
            format!(
                "audio geometry: {runs} runs, {:.2} ms each, the worst {:.2} ms, at most {} sounds; {built} meshes built, {:.1} ms each, the slowest {:.1} ms; {read} read from disk, {:.1} ms each; {} shapes taken from physics, {} doors put in; {} squares and {} doors of {} triangles at the end; {} on disk",
                each(n(&s.micros), runs),
                n(&s.worst_micros) as f64 / 1e3,
                n(&s.most_sounds),
                each(n(&s.built_micros), built),
                n(&s.built_worst) as f64 / 1e3,
                each(n(&s.read_micros), read),
                self.taken,
                self.doors,
                n(&s.squares),
                n(&s.movers),
                n(&s.triangles),
                cache_megabytes()
            )
        })
    }
}

/// Keeps the scene to what is in the world, sends the thread this frame's sounds and
/// takes what it last found (module notes).
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn feed(
    mut g: ResMut<Geometry>,
    phys: Option<ResMut<crate::phys::PhysState>>,
    player: Option<Res<Player>>,
    stage: Option<Res<Stage>>,
    acoustics: Option<Res<Acoustics>>,
    second: Option<Res<SecondListener>>,
    sounds: Query<(Entity, Option<&SoundAt>, Option<&Blockable>), Or<(With<SoundAt>, With<Blockable>)>>,
) {
    let g = &mut *g;
    let failed = g.link.as_ref().is_some_and(|l| l.shared.failed.load(Ordering::Relaxed));
    let on = stage.is_some_and(|s| s.kind() == StageKind::Advanced)
        && acoustics.as_ref().is_some_and(|a| a.occlusion() && a.geometry() && a.cues().behind)
        && SecondListener::ear(second.as_deref()).is_none()
        && g.library.is_some()
        && !failed;
    let (Some(mut phys), Some(player), Some(acoustics), true) = (phys, player, acoustics, on) else {
        if g.feeding {
            g.feeding = false;
            g.stop();
        }
        return;
    };
    if g.link.is_none() {
        let Some(hrtf) = g.library.clone() else { return };
        let (msgs, taken) = mpsc::channel();
        let shared = Arc::new(Shared::default());
        let theirs = shared.clone();
        match std::thread::Builder::new().name("acoustics".to_string()).spawn(move || run(hrtf, taken, theirs)) {
            Ok(_) => {
                info!("audio geometry: on; each cell's collision is made into the acoustic scene as the cell is prepared");
                g.link = Some(Link { msgs, shared });
            }
            Err(why) => {
                warn!("audio geometry: no thread ({why}); the rays answer alone");
                g.library = None;
                return;
            }
        }
    }
    if !g.feeding {
        // From now on physics lists what comes and goes; what is loaded already it
        // lists now (copied here, once).
        g.feeding = true;
        let started = Instant::now();
        phys.world.feed_soups(Some(want()));
        let events = phys.world.take_soup_events();
        if !events.is_empty() {
            info!("audio geometry: {} shapes already in the world copied in {:.1} ms", events.len(), started.elapsed().as_secs_f64() * 1e3);
        }
        g.take(events);
    } else if phys.world.soup_want().is_none() {
        // Something else switched the list off: ask again, and start over.
        g.stop();
        phys.world.feed_soups(Some(want()));
    }
    // Only while the list is kept is there anything to take, so `PhysState` is not
    // marked changed on the frames with nothing.
    let events = phys.bypass_change_detection().world.take_soup_events();
    g.take(events);
    if phys.travel_serial != g.travel {
        g.travel = phys.travel_serial;
        g.heard.clear();
    }
    let eye = player.eye();
    for _ in 0..CHUNKS_A_FRAME {
        let Some((at, soups)) = g.next_square(eye) else { break };
        g.send(Msg::Set(MeshKey::Square(at), soups));
    }
    g.follow_movers(&phys.world, eye, Instant::now());
    let Some(link) = &g.link else { return };
    link.shared.cache.store(acoustics.geometry_cache(), Ordering::Relaxed);
    let mut sources: Vec<(f32, u64, [f32; 3])> = Vec::new();
    for (entity, at, b) in &sounds {
        let Some(w) = b.map(|b| &b.0).or(at.map(|s| &s.pan)).and_then(|pan| pan.world()) else { continue };
        let toward = [w[0] - eye[0], w[1] - eye[1], w[2] - eye[2]];
        let distance = toward.iter().map(|c| c * c).sum::<f32>().sqrt();
        let Some(reach) = audio_occlusion::reach(distance).filter(|_| distance <= USE) else { continue };
        sources.push((distance, entity.to_bits(), std::array::from_fn(|i| (eye[i] + toward[i] / distance * reach) * METRES)));
    }
    sources.sort_by(|a, b| a.0.total_cmp(&b.0));
    sources.truncate(SOURCES);
    *lock(&link.shared.frame) = Some(Frame { listener: eye.map(|c| c * METRES), by_material: acoustics.transmission(), sources: sources.into_iter().map(|(_, id, at)| (id, at)).collect() });
    if g.ready(eye) {
        let Some(link) = &g.link else { return };
        g.heard.clone_from(&lock(&link.shared.heard));
    } else {
        g.heard.clear();
    }
}

fn report(mut exits: MessageReader<AppExit>, g: Res<Geometry>) {
    if exits.read().next().is_some() {
        if let Some(line) = g.line() {
            info!("{line}");
        }
    }
}

pub fn build(app: &mut App) {
    app.init_resource::<Geometry>()
        .add_systems(Update, feed.in_set(crate::sfx::SfxStep::Play).after(crate::sfx::pan_sounds).before(audio_occlusion::occlude))
        .add_systems(Last, report);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wall_wholly_in_the_way_is_heard_as_the_rays_hear_it() {
        for m in MATERIALS.into_iter().chain([WALL, HILL]) {
            let (gain, cutoff) = heard(Blocked { open: 0.0, through: bands(m) }, true).expect("blocked");
            assert!((gain - m.0).abs() < 0.01 && (cutoff / m.1 - 1.0).abs() < 0.03, "{m:?} came back as ({gain}, {cutoff})");
        }
        // With "Wall materials" off every surface is a plain wall.
        let (gain, cutoff) = heard(Blocked { open: 0.0, through: bands(MATERIALS[1]) }, false).unwrap();
        assert!((gain - WALL.0).abs() < 0.01 && (cutoff / WALL.1 - 1.0).abs() < 0.03);
    }

    #[test]
    fn a_sound_half_in_view_is_half_heard() {
        assert_eq!(heard(Blocked { open: 1.0, through: [0.0; 3] }, true), None);
        assert_eq!(heard(Blocked { open: 0.98, through: [0.0; 3] }, true), None);
        assert_eq!(heard(Blocked { open: f32::NAN, through: [0.0; 3] }, true), None, "a broken answer is no wall");
        let stone = bands(MATERIALS[0]);
        let mut last = (1.0, OPEN + 1.0);
        for open in [0.9, 0.7, 0.5, 0.3, 0.1, 0.0] {
            let now = heard(Blocked { open, through: stone }, true).unwrap();
            assert!(now.0 < last.0 && now.1 <= last.1, "{open}: {now:?} after {last:?}");
            assert!(now.0 >= open && now.0 <= 1.0 && now.1 >= 300.0 && now.1 <= OPEN);
            last = now;
        }
        // Nothing gets through at all: silent, not a fault.
        let shut = heard(Blocked { open: 0.0, through: [0.0; 3] }, true).unwrap();
        assert!(shut.0 == 0.0 && shut.1.is_finite());
        assert!(heard(Blocked { open: 0.0, through: [f32::NAN; 3] }, true).unwrap().0 == 0.0);
    }

    fn wall_at(x: f32) -> Arc<Soup> {
        Arc::new(Soup { vertices: vec![[x, 0.0, 0.0], [x + 70.0, 0.0, 0.0], [x, 0.0, 140.0]], triangles: vec![[0, 1, 2]], materials: vec![Some(41)], terrain: false })
    }

    #[test]
    fn shapes_are_one_mesh_in_metres() {
        let wall = wall_at(0.0);
        let ground = Arc::new(Soup { vertices: vec![[0.0, 70.0, 0.0], [70.0, 70.0, 0.0], [0.0, 140.0, 0.0]], triangles: vec![[0, 1, 2]], materials: vec![None], terrain: true });
        let plain = Arc::new(Soup { materials: vec![None], terrain: false, ..(*wall).clone() });
        let (vertices, triangles, material_of) = merged(&[wall, ground, plain]);
        assert_eq!(vertices.len(), 9);
        assert!((vertices[2][2] - 2.0).abs() < 1e-5 && (vertices[4][0] - 1.0).abs() < 1e-5);
        assert_eq!(triangles, [[0, 1, 2], [3, 4, 5], [6, 7, 8]]);
        assert_eq!(material_of, [41 % 32, GROUND, UNKNOWN]);
        let table = materials();
        assert_eq!(table.len(), 34);
        assert!(material_of.iter().all(|&m| (m as usize) < table.len()));
        assert!(table.iter().all(|t| t[0] >= t[1] && t[1] >= t[2] && t[0] <= 1.0 && t[2] > 0.0));
        assert_eq!(merged(&[]).1.len(), 0);
    }

    #[test]
    fn the_world_is_cut_in_squares() {
        assert_eq!(chunk_of([10.0, 10.0, 500.0]), (0, 0));
        assert_eq!(chunk_of([-10.0, 4100.0, 0.0]), (-1, 1));
        assert_eq!(chunk_of([8192.0, -4096.0, 0.0]), (2, -1));
    }

    /// What physics lists becomes squares to send, the nearest first, each with its
    /// shapes in one order whatever order they came in.
    #[test]
    fn what_comes_and_goes_changes_its_square_only() {
        let mut g = Geometry::default();
        let (near, far) = (wall_at(100.0), wall_at(3.0 * CHUNK + 100.0));
        g.take(vec![SoupEvent::Ref(9, near.clone()), SoupEvent::Ref(4, wall_at(200.0)), SoupEvent::Ref(7, far.clone())]);
        assert_eq!(g.dirty.iter().copied().collect::<Vec<_>>(), [(0, 0), (3, 0)]);
        // From beside the far one, the far square first.
        let (at, soups) = g.next_square([3.0 * CHUNK, 0.0, 0.0]).unwrap();
        assert_eq!((at, soups.len()), ((3, 0), 1));
        let (at, soups) = g.next_square([3.0 * CHUNK, 0.0, 0.0]).unwrap();
        assert_eq!(at, (0, 0));
        assert!((soups[0].vertices[0][0] - 200.0).abs() < 0.01 && (soups[1].vertices[0][0] - 100.0).abs() < 0.01, "by reference, not by arrival");
        assert!(g.next_square([0.0; 3]).is_none());
        // One goes: its square only. One moves to another square: both.
        g.take(vec![SoupEvent::RefGone(7)]);
        assert_eq!(g.dirty.iter().copied().collect::<Vec<_>>(), [(3, 0)]);
        assert_eq!(g.next_square([0.0; 3]).unwrap().1.len(), 0, "an empty square is sent as empty, so its mesh goes");
        g.take(vec![SoupEvent::Ref(9, far), SoupEvent::RefGone(12345)]);
        assert_eq!(g.dirty.iter().copied().collect::<Vec<_>>(), [(0, 0), (3, 0)]);
        assert_eq!(g.parts.len(), 2);
        // Not ready with no thread, and near only counts the squares round the listener.
        assert!(!g.ready([0.0; 3]));
        assert!(!g.near_is_built([0.0; 3], &HashSet::new()));
        assert!(g.near_is_built([-3.0 * CHUNK, 0.0, 0.0], &HashSet::new()));
        assert!(!g.near_is_built([-3.0 * CHUNK, 0.0, 0.0], &HashSet::from([(-4, 1)])));
    }

    #[test]
    fn a_mesh_on_disk_is_named_by_what_it_is_made_of_and_read_only_whole() {
        let (v, t, m) = merged(&[wall_at(0.0)]);
        let table = materials();
        let name = mesh_name(&v, &t, &m, &table);
        assert_eq!(name.len(), 32);
        assert_eq!(name, mesh_name(&v, &t, &m, &table));
        let (v2, ..) = merged(&[wall_at(1.0)]);
        assert_ne!(name, mesh_name(&v2, &t, &m, &table));
        assert_ne!(name, mesh_name(&v, &t, &[UNKNOWN], &table));
        assert_ne!(name, mesh_name(&v, &t, &m, &table[..33]));
        let file = framed(&[1, 2, 3, 4]);
        assert_eq!(unframed(&file), Some(vec![1u8, 2, 3, 4]));
        let long = vec![7u8; 100_000];
        assert!(framed(&long).len() < 2000, "deflated");
        assert_eq!(unframed(&framed(&long)), Some(long));
        let mut bad = file.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert_eq!(unframed(&bad), None, "a changed byte");
        assert_eq!(unframed(&file[..file.len() - 1]), None, "cut short");
        assert_eq!(unframed(&framed(&[])), None);
        assert_eq!(unframed(b"short"), None);
        // In a folder: written whole, read back, and anything else there is not a mesh.
        let dir = std::env::temp_dir().join(format!("nvf-geometry-cache-{}", std::process::id()));
        let cache = Cache { dir: Some(dir.clone()), least: 0 };
        assert_eq!(cache.read(&name), None);
        cache.write(&name, &[9, 8, 7]);
        assert_eq!(cache.read(&name), Some(vec![9, 8, 7]));
        assert_eq!(cache_files(&dir).len(), 1);
        std::fs::write(dir.join(format!("{name}.{CACHE_EXT}")), b"not a mesh").unwrap();
        assert_eq!(cache.read(&name), None);
        assert_eq!(Cache { dir: None, least: 0 }.read(&name), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// With the library named in `NVF_PHONON`: the thread builds what it is sent, answers
    /// for a sound behind it, reads the same square from disk the second time, and a
    /// square sent as empty is taken out.
    #[test]
    fn with_the_library_the_thread_builds_answers_and_reads_back() {
        let Some(dll) = std::env::var_os(crate::acoustics::LIBRARY_ENV).map(PathBuf::from).filter(|p| p.is_file()) else { return };
        let hrtf = Hrtf::load(&dll, 48_000, 256).unwrap();
        let scene = DirectScene::new(&hrtf, SOURCES, SAMPLES).unwrap();
        let dir = std::env::temp_dir().join(format!("nvf-geometry-thread-{}", std::process::id()));
        let mut meshes = Meshes { scene, table: materials(), held: HashMap::new(), cache: Cache { dir: Some(dir.clone()), least: 0 }, unsaved: HashMap::new() };
        let shared = Shared::default();
        shared.cache.store(true, Ordering::Relaxed);
        // A wall 10 m wide and 6 m high across +y, 5 m off.
        let wall = Arc::new(Soup {
            vertices: vec![[-350.0, 350.0, -210.0], [350.0, 350.0, -210.0], [350.0, 350.0, 210.0], [-350.0, 350.0, 210.0]],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
            materials: vec![Some(0), Some(0)],
            terrain: false,
        });
        let behind = [SourceAt { at: [0.0, 10.0, 0.0], radius: 1.0 }];
        let mut out = Vec::new();
        meshes.set(MeshKey::Square((0, 0)), std::slice::from_ref(&wall), &shared);
        meshes.scene.run([0.0; 3], &behind, &mut out);
        assert!(out[0].open < 0.05, "{out:?}");
        assert_eq!((shared.built.load(Ordering::Relaxed), shared.read.load(Ordering::Relaxed)), (1, 0));
        // Not on disk until it has stood a while.
        meshes.keep_one(Duration::from_secs(3600), &shared);
        assert_eq!(cache_files(&dir).len(), 0);
        meshes.keep_one(Duration::ZERO, &shared);
        assert_eq!(cache_files(&dir).len(), 1);
        // A square too small to be worth a file is built and not kept.
        meshes.cache.least = 3;
        meshes.set(MeshKey::Square((5, 5)), std::slice::from_ref(&wall), &shared);
        assert!(meshes.unsaved.is_empty());
        meshes.set(MeshKey::Square((5, 5)), &[], &shared);
        meshes.cache.least = 0;
        shared.built.store(1, Ordering::Relaxed);
        // The same square again: from disk, and it hides as before.
        meshes.set(MeshKey::Square((0, 0)), std::slice::from_ref(&wall), &shared);
        meshes.scene.run([0.0; 3], &behind, &mut out);
        assert!(out[0].open < 0.05, "{out:?}");
        assert_eq!((shared.built.load(Ordering::Relaxed), shared.read.load(Ordering::Relaxed)), (1, 1));
        assert_eq!(meshes.held.len(), 1);
        // A door is built, never kept on disk; a mesh set to nothing goes.
        meshes.set(MeshKey::Mover(5), &[wall], &shared);
        assert_eq!((shared.built.load(Ordering::Relaxed), cache_files(&dir).len()), (2, 1));
        meshes.set(MeshKey::Mover(5), &[], &shared);
        meshes.set(MeshKey::Square((0, 0)), &[], &shared);
        meshes.scene.run([0.0; 3], &behind, &mut out);
        assert!(meshes.held.is_empty() && out[0].open > 0.95, "{out:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
