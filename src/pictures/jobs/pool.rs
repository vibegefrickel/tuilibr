//! The decode pool of the thumbnails: the threads of the jobs and of the cache reads. The app
//! sets the bound of the parallel jobs of each phase (`queue::JobSlots`).

use crate::pictures::names::app_name;
use std::sync::OnceLock;

/// A QOI read takes one core. More threads than cores give nothing.
const MAX_CACHE_READ_THREADS: usize = 8;

/// The phase of a thumbnail job. Each phase has its own slots, and the cache reads their own pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThumbPhase {
    /// A read of the disk cache: a QOI decode.
    CacheRead,
    /// A fast first picture: an embedded thumbnail or a downscaled decode.
    Preview,
    /// The final thumbnail from the full decode.
    Sharp,
}

/// A cache hit never waits for a cold HEIC or sips decode to free a thread.
pub fn spawn_job(phase: ThumbPhase, job: impl FnOnce() + Send + 'static) {
    match cache_read_pool() {
        Some(pool) if phase == ThumbPhase::CacheRead => pool.spawn(job),
        _ => rayon::spawn(job),
    }
}

/// `None` when the build failed: the reads then share the global pool.
fn cache_read_pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(rayon::current_num_threads().min(MAX_CACHE_READ_THREADS))
            .thread_name(|index| format!("{}-cache-read-{index}", app_name()))
            // Without a handler, rayon aborts the process on a panic of a job, and the terminal
            // stays in raw mode. The panic hook of the app already reported the panic.
            .panic_handler(|_| {})
            .build()
            .ok()
    })
    .as_ref()
}

#[cfg(test)]
mod tests {
    use super::{ThumbPhase, spawn_job};
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn a_panic_of_a_cache_read_job_leaves_the_pool_running() {
        spawn_job(ThumbPhase::CacheRead, || panic!("a cache read panics"));
        let (tx, rx) = mpsc::channel();
        spawn_job(ThumbPhase::CacheRead, move || tx.send(()).unwrap());
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
    }
}
