//! The game's own task pool for reading files and turning them into something usable:
//! cell lists and terrain (`nvforever::world`), models with their textures
//! ([`crate::model`]), actor parts and animation clips ([`crate::actor`]) and the actor
//! read-ahead (`nvforever::readahead`).
//!
//! These used to run on Bevy's async compute pool, which is where render pipelines compile
//! [documented: bevy_render 0.20.1 `render_resource/pipeline_cache.rs`], and the first
//! render frame waits on such a compile [documented: bevy_core_pipeline upscaling, see
//! `nvforever::blit_warm`; that it queued behind the reads is a hypothesis from the pipeline
//! logs, #1732]. Forcing that pool's size changed the start's loading screen from 7.4 s at
//! 1 thread to 3.0 s at 4 [observed: #1732].
//!
//! Why not Bevy's I/O pool, which has the same size: the asset server loads the embedded
//! shaders on it [documented: bevy_asset 0.20.1 `server/mod.rs`], at the same moment the
//! start's reads begin, so compiles would wait behind the reads there instead; and sound
//! decodes went there to stay clear of these reads (`nvf_play::sfx`, `prefetch`) [design].
//!
//! The work is more parsing and decoding than waiting on a disk, so a thread here keeps a
//! core busy and the pool is no larger than the one the reads had: 25 % of the logical
//! threads, 1 to 4, Bevy's rule for the async compute pool [documented: bevy_app 0.20.1
//! `task_pool_plugin.rs`] [design]. Nothing limits how much is queued here beyond what its
//! callers ask for; the tasks are the same `Task`s as on any pool, polled and dropped the
//! same way.
//!
//! Test aid `NVF_PLAY_TEST_READ_THREADS=<n>` (more than 0) sets the size, next to
//! `NVF_PLAY_TEST_ASYNC_THREADS` for the async compute pool (`nvforever` `task_pools`), to
//! compare with a smaller machine's: set both, as a smaller machine would have both smaller.

use bevy::tasks::{available_parallelism, Task, TaskPool, TaskPoolBuilder};
use std::future::Future;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

/// The pool, made on first use (a viewer or a test needs no plugin for it).
pub fn read_pool() -> &'static TaskPool {
    static POOL: OnceLock<TaskPool> = OnceLock::new();
    POOL.get_or_init(|| {
        let aid = std::env::var("NVF_PLAY_TEST_READ_THREADS").ok();
        let threads = thread_count(aid.as_deref(), available_parallelism());
        bevy::log::info!("read pool threads: {threads}");
        TaskPoolBuilder::new().num_threads(threads).thread_name("NVF Read Pool".to_string()).build()
    })
}

/// The pool's size: the test aid's value if it is a number above 0, otherwise a quarter of
/// the `logical` threads, rounded as Bevy rounds, from 1 to 4.
fn thread_count(aid: Option<&str>, logical: usize) -> usize {
    aid.and_then(|v| v.trim().parse().ok()).filter(|&n| n > 0).unwrap_or(((logical + 2) / 4).clamp(1, 4))
}

// Counting how long work waits before a worker begins it [design: measurement only]: the
// pools that submit through [`spawn_measured`] report waiting separately from working, so a
// reader can tell a full queue from slow reads. Plain atomics, so submit pays no lock and
// allocates nothing for them.

/// Jobs submitted and not yet begun, counted up at submit and down when a worker starts one.
static QUEUED_NOW: AtomicU32 = AtomicU32::new(0);
/// The most jobs ever queued at once since the last [`take_stats`].
static QUEUED_PEAK: AtomicU32 = AtomicU32::new(0);
/// The waits of every job that began since the last [`take_stats`], added up.
static WAIT_NS_TOTAL: AtomicU64 = AtomicU64::new(0);
/// Jobs that began since the last [`take_stats`].
static STARTED: AtomicU64 = AtomicU64::new(0);
/// The longest wait of any job since the last [`take_stats`].
static WAIT_NS_WORST: AtomicU64 = AtomicU64::new(0);

/// A job's place in [`QUEUED_NOW`], given up when a worker begins it or when the returned
/// [`Task`] is dropped before then, so a cancelled job leaves no phantom in the queue.
struct QueuedJob {
    started: bool,
}

impl Drop for QueuedJob {
    fn drop(&mut self) {
        if !self.started {
            QUEUED_NOW.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

/// Submits `future` to [`read_pool`] and records how long it waited before a worker began it
/// [design: measurement only], with the same result the pool's own `spawn` returns.
pub fn spawn_measured<F, T>(future: F) -> Task<T>
where
    F: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    let submitted = Instant::now();
    let queued = QUEUED_NOW.fetch_add(1, Ordering::Relaxed) + 1;
    QUEUED_PEAK.fetch_max(queued, Ordering::Relaxed);
    // Made here and moved into the job: dropped unstarted with a cancelled task.
    let job = QueuedJob { started: false };
    read_pool().spawn(async move {
        // The whole guard moves in (naming only its field would copy the field and drop
        // the guard at submit).
        let mut job = job;
        let wait = submitted.elapsed().as_nanos() as u64;
        WAIT_NS_TOTAL.fetch_add(wait, Ordering::Relaxed);
        STARTED.fetch_add(1, Ordering::Relaxed);
        WAIT_NS_WORST.fetch_max(wait, Ordering::Relaxed);
        job.started = true;
        QUEUED_NOW.fetch_sub(1, Ordering::Relaxed);
        future.await
    })
}

/// One window of [`read_pool`] timings, from one [`take_stats`] to the next.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReadPoolStats {
    /// Jobs submitted and not yet begun right now.
    pub queued_now: u32,
    /// The most jobs ever queued at once in the window.
    pub queued_peak: u32,
    /// Jobs that began in the window.
    pub started: u64,
    /// The mean wait before a job began in the window, in milliseconds.
    pub wait_ms_mean: f32,
    /// The longest wait before a job began in the window, in milliseconds.
    pub wait_ms_worst: f32,
}

/// Reads the window's counters and opens a new one [design: measurement only]: the peak, the
/// totals and the worst wait go back to zero, and the queue right now carries on untouched.
pub fn take_stats() -> ReadPoolStats {
    let queued_now = QUEUED_NOW.load(Ordering::Relaxed);
    let queued_peak = QUEUED_PEAK.swap(queued_now, Ordering::Relaxed);
    let started = STARTED.swap(0, Ordering::Relaxed);
    let total = WAIT_NS_TOTAL.swap(0, Ordering::Relaxed);
    let worst = WAIT_NS_WORST.swap(0, Ordering::Relaxed);
    let mean = if started == 0 { 0.0 } else { total as f64 / started as f64 / 1_000_000.0 };
    ReadPoolStats {
        queued_now,
        queued_peak: queued_peak.max(queued_now),
        started,
        wait_ms_mean: mean as f32,
        wait_ms_worst: worst as f32 / 1_000_000.0,
    }
}

// How long a model takes from being asked for to being prepared [design: measurement only]:
// the wait above plus the read and the preparation, which is what a cell waiting for its
// models feels. The main thread takes the result in on its next frame, which is not counted.

/// The upper bounds of the buckets a model's time is counted in, in milliseconds, with one
/// more bucket after the last for anything longer [design: one frame at 60 Hz, then steps up
/// to the 1.5 s a cell waits for its read-ahead and beyond].
pub const READY_BOUNDS_MS: [f32; 7] = [16.0, 50.0, 100.0, 250.0, 500.0, 1000.0, 2000.0];

/// Models counted per bucket of [`READY_BOUNDS_MS`] since the last [`take_ready`].
static READY_BUCKETS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
/// Their times added up, in nanoseconds.
static READY_NS_TOTAL: AtomicU64 = AtomicU64::new(0);
/// The longest of their times, in nanoseconds.
static READY_NS_WORST: AtomicU64 = AtomicU64::new(0);

/// The bucket of [`READY_BOUNDS_MS`] a time of `ms` belongs to: the first whose bound is not
/// below it, or the one past the last.
fn ready_bucket(ms: f32) -> usize {
    READY_BOUNDS_MS.iter().position(|&bound| ms <= bound).unwrap_or(READY_BOUNDS_MS.len())
}

/// Counts one model that was asked for at `asked` and is prepared now. Called on the worker
/// thread as it finishes: three atomic adds.
pub fn record_ready(asked: Instant) {
    let ns = asked.elapsed().as_nanos() as u64;
    READY_BUCKETS[ready_bucket(ns as f32 / 1_000_000.0)].fetch_add(1, Ordering::Relaxed);
    READY_NS_TOTAL.fetch_add(ns, Ordering::Relaxed);
    READY_NS_WORST.fetch_max(ns, Ordering::Relaxed);
}

/// One window of model times, from one [`take_ready`] to the next.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ReadyStats {
    /// Models per bucket of [`READY_BOUNDS_MS`], the last being those above every bound.
    pub buckets: [u64; 8],
    /// The mean time from asked to prepared, in milliseconds (0 with no model).
    pub ms_mean: f32,
    /// The longest such time, in milliseconds.
    pub ms_worst: f32,
}

impl ReadyStats {
    fn new(buckets: [u64; 8], total_ns: u64, worst_ns: u64) -> Self {
        let count: u64 = buckets.iter().sum();
        let mean = if count == 0 { 0.0 } else { total_ns as f64 / count as f64 / 1_000_000.0 };
        Self { buckets, ms_mean: mean as f32, ms_worst: worst_ns as f32 / 1_000_000.0 }
    }

    /// The figures as the exit summary writes them, the buckets in the order of
    /// [`READY_BOUNDS_MS`] with the overflow last.
    pub fn summary(&self) -> String {
        let buckets: Vec<String> = self.buckets.iter().map(u64::to_string).collect();
        format!("model ready ms mean {:.1} max {:.1}, buckets {}", self.ms_mean, self.ms_worst, buckets.join("/"))
    }
}

/// Reads the window's model times and opens a new one [design: measurement only].
pub fn take_ready() -> ReadyStats {
    let buckets = std::array::from_fn(|i| READY_BUCKETS[i].swap(0, Ordering::Relaxed));
    ReadyStats::new(buckets, READY_NS_TOTAL.swap(0, Ordering::Relaxed), READY_NS_WORST.swap(0, Ordering::Relaxed))
}
#[cfg(test)]
mod tests {
    use super::*;
    use bevy::tasks::block_on;

    #[test]
    fn a_quarter_of_the_threads_from_one_to_four() {
        for (logical, threads) in [(1, 1), (2, 1), (4, 1), (5, 1), (6, 2), (8, 2), (10, 3), (12, 3), (14, 4), (16, 4), (32, 4), (128, 4)] {
            assert_eq!(thread_count(None, logical), threads, "{logical} logical threads");
        }
    }

    #[test]
    fn the_test_aid_sets_the_size_unless_it_would_leave_no_thread() {
        assert_eq!(thread_count(Some("1"), 32), 1);
        assert_eq!(thread_count(Some("16"), 4), 16);
        assert_eq!(thread_count(Some("0"), 32), 4);
        assert_eq!(thread_count(Some("many"), 8), 2);
    }

    /// One test for the counters: they are the process's, so two tests would read each
    /// other's jobs.
    #[test]
    fn measured_jobs_are_counted_while_they_wait_and_when_they_begin() {
        let _ = take_stats();
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let wait = std::sync::Mutex::new(wait);
        // More jobs than the pool has threads at its largest (4): some must wait.
        let blocker = spawn_measured(async move { wait.lock().unwrap().recv().ok() });
        let rest: Vec<_> = (0..8).map(|_| spawn_measured(async { std::thread::sleep(std::time::Duration::from_millis(2)) })).collect();
        go.send(()).unwrap();
        block_on(blocker);
        for task in rest {
            block_on(task);
        }
        let stats = take_stats();
        assert_eq!(stats.started, 9);
        assert_eq!(stats.queued_now, 0);
        assert!(stats.queued_peak >= 1 && stats.queued_peak <= 9, "{stats:?}");
        assert!(stats.wait_ms_worst >= stats.wait_ms_mean, "{stats:?}");
        let again = take_stats();
        assert_eq!((again.started, again.queued_peak, again.wait_ms_worst), (0, 0, 0.0));
    }

    #[test]
    fn a_time_goes_in_the_first_bucket_whose_bound_is_not_below_it() {
        assert_eq!(ready_bucket(0.0), 0);
        assert_eq!(ready_bucket(16.0), 0);
        assert_eq!(ready_bucket(16.1), 1);
        assert_eq!(ready_bucket(2000.0), 6);
        assert_eq!(ready_bucket(5000.0), 7);
    }

    #[test]
    fn the_ready_summary_gives_mean_worst_and_buckets_and_zeros_when_empty() {
        let none = ReadyStats::new([0; 8], 0, 0);
        assert_eq!(none.summary(), "model ready ms mean 0.0 max 0.0, buckets 0/0/0/0/0/0/0/0");
        let some = ReadyStats::new([1, 0, 1, 0, 0, 0, 0, 1], 3_090_000_000, 3_000_000_000);
        assert_eq!(some.summary(), "model ready ms mean 1030.0 max 3000.0, buckets 1/0/1/0/0/0/0/1");
    }

    #[test]
    fn tasks_run_on_the_pools_own_threads() {
        let name = block_on(read_pool().spawn(async { std::thread::current().name().map(str::to_string) }));
        assert!(name.is_some_and(|n| n.starts_with("NVF Read Pool")));
    }
}
