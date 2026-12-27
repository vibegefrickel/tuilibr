//! The facts that the player needs before the first frame: the size after the rotation, the
//! frame rate, the duration, the HDR curve and the bit depth.
//!
//! One `ffprobe` process reads them from the headers and writes JSON. An animated image (GIF,
//! WebP, APNG, AVIS) takes its rate and its length from the packet durations. Its container
//! tells no frame rate that fits the frame delays.

mod parse;

use super::tone_map::{Hdr, Primaries};
use crate::pictures::decode::extensions::{argument_path, has_extension};
use crate::pictures::jobs::disk_cache::FileStamp;
use crate::programs::output_within;
use lru::LruCache;
use parse::{parse, parse_frame_peak};
use std::collections::HashSet;
use std::ffi::OsString;
use std::io;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Condvar, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// The header facts of a video. The size is the size on the screen, after the rotation.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoInfo {
    /// The width in pixels on the screen.
    pub width: u32,
    /// The height in pixels on the screen.
    pub height: u32,
    /// The clockwise rotation of the display matrix: 0, 90, 180 or 270 degrees.
    pub rotation: u16,
    /// The pacing rate: `avg_frame_rate`, `r_frame_rate` for a variable rate, or the packet
    /// durations of an animation.
    pub fps: f64,
    /// The length in seconds. 0 for a container that does not tell the length.
    pub duration: f64,
    /// The HDR curve, `None` for an SDR stream.
    pub hdr: Option<Hdr>,
    /// The HDR10 peak in nits (`decode::hdr::hdr10_peak`), `None` without plausible metadata.
    pub hdr_peak: Option<f64>,
    /// An untagged stream is BT.709, as sRGB.
    pub primaries: Primaries,
    /// The layout of the samples. It picks the frame format that `VideoToolbox` gives back.
    pub samples: Samples,
    /// True for a stream that `VideoToolbox` decodes. ffmpeg 9 gives it no stream above 10 bits
    /// except `ProRes`, so a 12-bit HEVC or VP9 clip starts in software.
    pub hardware: bool,
    /// How ffmpeg gets the output rate `fps`.
    pub rate: Rate,
    /// The stream that ffmpeg maps. An AVIS file holds its still item first and its sequence
    /// second.
    pub stream: usize,
    /// The gray alpha stream of an AVIS sequence with transparency, `None` for another file.
    /// ffmpeg merges it into `stream` with `alphamerge`.
    pub alpha_stream: Option<usize>,
}

/// The sample layout of a stream, from its pixel format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Samples {
    /// The bits per sample, 8 for a pixel format without a depth.
    pub depth: u8,
    /// The chroma subsampling.
    pub chroma: Chroma,
    /// True for a pixel format with an alpha channel.
    pub alpha: bool,
}

impl Samples {
    /// The 8-bit 4:2:0 layout without alpha of most clips.
    #[cfg(any(test, feature = "test-support"))]
    pub const NV12: Self = Self {
        depth: 8,
        chroma: Chroma::Yuv420,
        alpha: false,
    };
}

/// The chroma subsampling of a stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chroma {
    /// Half the width and half the height.
    Yuv420,
    /// Half the width.
    Yuv422,
    /// No subsampling.
    Yuv444,
}

/// How ffmpeg gets the output rate `fps`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rate {
    /// ffmpeg writes the frames as they are.
    Constant,
    /// ffmpeg duplicates or drops frames to the constant rate `fps`, see
    /// `parse::variable_fps`.
    Variable,
    /// ffmpeg decodes it in software at the exact rate `fps`.
    Animation,
}

impl VideoInfo {
    /// True for an animated image that decodes in software at its exact rate.
    pub fn is_animation(&self) -> bool {
        self.rate == Rate::Animation
    }

    /// The time of one frame at the pacing rate, at most 1 hour. A player adds it to an
    /// `Instant`, so a crafted rate near 0 must not give a huge interval.
    pub fn frame_interval(&self) -> Duration {
        Duration::from_secs_f64(1.0 / self.fps.max(MIN_FPS))
    }
}

/// The slowest pacing rate: one frame per hour.
const MIN_FPS: f64 = 1.0 / 3600.0;

/// The packets of the timing walk. The walk runs on the UI thread before the first frame.
const TIMING_PACKETS: usize = 16;

/// One packet more than [`TIMING_PACKETS`] tells whether the walk reached the end.
const PACKET_LIMIT: usize = TIMING_PACKETS + 1;

/// `-read_intervals` counts the packets of all video streams, and an AVIS file interleaves its
/// still item with its sequence.
const AVIS_PACKET_LIMIT: usize = 2 * PACKET_LIMIT;

/// ffprobe tells no length for a WebP or an APNG file, so the walk sums all its packets. A walk
/// of 600 frames in 12 MB takes 20 to 30 ms. A walk that times out falls back to
/// [`PACKET_LIMIT`].
const FULL_WALK_PACKET_LIMIT: usize = 4096;

/// The animation extensions without a container length.
const FULL_WALK_EXTENSIONS: &[&str] = &["webp", "png", "apng"];

/// A file on a stalled volume must not hold the UI thread or a thumbnail slot for longer.
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

const PROBE_CACHE_ENTRIES: usize = 1024;

const STREAM_ENTRIES: &str = "stream=index,codec_name,width,height,pix_fmt,color_transfer,\
    color_primaries,r_frame_rate,avg_frame_rate,time_base,nb_frames:\
    stream_disposition=default,attached_pic:\
    stream_side_data=side_data_type,rotation,max_luminance,max_content:format=duration";

/// `None` for a file without an animation extension.
fn packet_limit(path: &Path) -> Option<usize> {
    if !super::animation::has_animation_extension(path) {
        return None;
    }
    Some(if has_extension(path, &["avif"]) {
        AVIS_PACKET_LIMIT
    } else if has_extension(path, FULL_WALK_EXTENSIONS) {
        FULL_WALK_PACKET_LIMIT
    } else {
        PACKET_LIMIT
    })
}

/// Only an animation reads packets, at most `packet_limit`.
fn probe_args(video: &Path, packet_limit: Option<usize>) -> Vec<OsString> {
    let entries = if packet_limit.is_some() {
        format!("{STREAM_ENTRIES}:packet=stream_index,duration")
    } else {
        STREAM_ENTRIES.to_owned()
    };
    let mut args: Vec<OsString> = ["-v", "error", "-select_streams", "v", "-of", "json"]
        .into_iter()
        .map(OsString::from)
        .collect();
    args.extend([OsString::from("-show_entries"), OsString::from(entries)]);
    if let Some(limit) = packet_limit {
        args.extend([
            OsString::from("-read_intervals"),
            OsString::from(format!("%+#{limit}")),
        ]);
    }
    args.extend([OsString::from("-i"), argument_path(video).into_os_string()]);
    args
}

/// A stream can carry its HDR10 metadata only in the SEI of each frame, without `mdcv` and
/// `clli` in its sample entry. ffprobe then decodes the first frame. This costs 1.2 times the
/// stream probe at 1080p and up to 1.7 times at 4K.
fn frame_peak_args(video: &Path, stream: usize) -> Vec<OsString> {
    let mut args: Vec<OsString> = ["-v", "error", "-of", "json", "-read_intervals", "%+#1"]
        .into_iter()
        .map(OsString::from)
        .collect();
    args.extend([
        OsString::from("-select_streams"),
        OsString::from(stream.to_string()),
        OsString::from("-show_entries"),
        OsString::from("frame_side_data=side_data_type,max_luminance,max_content"),
        OsString::from("-i"),
        argument_path(video).into_os_string(),
    ]);
    args
}

/// A failed frame probe leaves the default peak. The probe gets at most `timeout`.
fn frame_peak(program: &Path, path: &Path, stream: usize, timeout: Duration) -> Option<f64> {
    if timeout.is_zero() {
        return None;
    }
    let mut command = Command::new(program);
    command.args(frame_peak_args(path, stream));
    let output = output_within(command, timeout).ok()?;
    if !output.status.success() {
        return None;
    }
    parse_frame_peak(&output.stdout).ok().flatten()
}

/// Read the header of `path` with `ffprobe`. Only a PQ stream without HDR10 stream metadata
/// decodes its first frame.
pub fn probe(program: &Path, path: &Path) -> io::Result<VideoInfo> {
    probe_within(program, path, PROBE_TIMEOUT)
}

/// Run one `ffprobe` of `path` with the packet limit `limit`, for at most `timeout`.
fn run_probe(
    program: &Path,
    path: &Path,
    limit: Option<usize>,
    timeout: Duration,
) -> io::Result<Output> {
    let mut command = Command::new(program);
    command.args(probe_args(path, limit));
    output_within(command, timeout)
}

/// [`probe`] with the time limit `timeout` for all `ffprobe` runs together.
///
/// The full walk of a WebP or APNG file gets three quarters of `timeout`. If it times out, the
/// probe runs once more with [`PACKET_LIMIT`] in the last quarter. That walk reads at most
/// [`TIMING_PACKETS`] packets, so it stays short on the UI thread. The length stays unknown, and the animation plays as a loop.
fn probe_within(program: &Path, path: &Path, timeout: Duration) -> io::Result<VideoInfo> {
    let deadline = Instant::now() + timeout;
    let mut packet_limit = packet_limit(path);
    // One budget: the retry takes a quarter of `timeout`, so both runs together stay in it.
    let (walk_time, retry_time) = if packet_limit == Some(FULL_WALK_PACKET_LIMIT) {
        (timeout.saturating_sub(timeout / 4), timeout / 4)
    } else {
        (timeout, Duration::ZERO)
    };
    let output = match run_probe(program, path, packet_limit, walk_time) {
        Err(error)
            if error.kind() == io::ErrorKind::TimedOut
                && packet_limit == Some(FULL_WALK_PACKET_LIMIT) =>
        {
            packet_limit = Some(PACKET_LIMIT);
            run_probe(program, path, packet_limit, retry_time)?
        }
        result => result?,
    };
    if !output.status.success() {
        let text = String::from_utf8_lossy(&output.stderr);
        let reason = text.lines().map(str::trim).rfind(|line| !line.is_empty());
        return Err(invalid(reason.unwrap_or("ffprobe could not read the file")));
    }
    let mut info = parse(&output.stdout, packet_limit)?;
    if info.hdr == Some(Hdr::Pq) && info.hdr_peak.is_none() {
        let left = deadline.saturating_duration_since(Instant::now());
        info.hdr_peak = frame_peak(program, path, info.stream, left);
    }
    // ffprobe reports no profile for an animated WebP or APNG. The file can carry one.
    if info.is_animation()
        && info.hdr.is_none()
        && info.primaries == Primaries::Bt709
        && let Some(primaries) = super::animation::embedded_primaries(path)
    {
        info.primaries = primaries;
    }
    Ok(info)
}

static PROBES: LazyLock<ProbeCache> = LazyLock::new(|| ProbeCache::new(PROBE_CACHE_ENTRIES));

/// The probe of `path` from the session cache, else a new probe.
///
/// The thumbnail job probes each video of the grid, so the start of the player runs no `ffprobe`.
/// A failed probe stays in the cache too: a second call for the unchanged file gives the same
/// error kind and text at once. A timeout probes again after 60 s.
pub fn probe_cached(program: &Path, path: &Path) -> io::Result<VideoInfo> {
    PROBES.get_or_probe(path, || probe(program, path))
}

/// The cached probe of `path`, or `None`. It starts no `ffprobe`.
pub fn probe_peek(path: &Path) -> Option<VideoInfo> {
    PROBES.peek(path)
}

/// Put a probe into the session cache, for the tests of other modules.
#[cfg(any(test, feature = "test-support"))]
#[expect(
    clippy::unwrap_used,
    reason = "a seeded probe runs no program and never fails"
)]
pub fn seed_probe(path: &Path, info: VideoInfo) {
    PROBES.get_or_probe(path, || Ok(info)).unwrap();
}

/// Marks `path` after a failed GPU run and a software run with a frame.
///
/// Later probes of the file answer `hardware: false`, so every start skips the GPU. A changed
/// file drops the entry.
pub fn remember_software(path: &Path) {
    PROBES.mark_software(path);
}

/// The time after which a probe without an answer of ffprobe runs again: a timeout or a failed
/// start. A disk that wakes up or a busy machine can stall one probe of a good file, and ffprobe
/// can fail to start once, as during an update of the program.
const TIMEOUT_RETRY: Duration = Duration::from_secs(60);

/// The probes of the session, keyed by path. A changed mtime or length probes again.
struct ProbeCache {
    state: Mutex<CacheState>,
    /// Wakes the callers that wait for a probe of their path.
    probed: Condvar,
    /// `TIMEOUT_RETRY`, a field so that a test needs no wait.
    timeout_retry: Duration,
}

/// The result of one probe. `io::Error` is not `Clone`, so an error keeps its kind and its text.
type Probed = Result<VideoInfo, (io::ErrorKind, String)>;

/// The probe result again as an `io::Result`.
fn rebuilt(probed: &Probed) -> io::Result<VideoInfo> {
    probed
        .clone()
        .map_err(|(kind, text)| io::Error::new(kind, text))
}

struct CacheState {
    /// The stamp of the file, the result and the time of the probe.
    entries: LruCache<PathBuf, (FileStamp, Probed, Instant)>,
    /// The paths whose ffprobe runs now.
    probing: HashSet<PathBuf>,
    /// The callers that wait now, so that a test releases a probe only after a wait started.
    #[cfg(test)]
    waiters: usize,
}

impl ProbeCache {
    fn new(capacity: usize) -> Self {
        let capacity = NonZeroUsize::new(capacity).unwrap_or(NonZeroUsize::MIN);
        Self {
            state: Mutex::new(CacheState {
                entries: LruCache::new(capacity),
                probing: HashSet::new(),
                #[cfg(test)]
                waiters: 0,
            }),
            probed: Condvar::new(),
            timeout_retry: TIMEOUT_RETRY,
        }
    }

    /// A success and a failure both go into the cache, so that a stalled file holds the UI
    /// thread for one time limit only. After `timeout_retry`, a timeout or a failed start probes again. A second
    /// caller for the same path waits for the running probe, and the lock stays free while
    /// ffprobe runs. When that probe panics, the waiter fails and starts no second ffprobe. When
    /// that probe ends for another stamp, as for a file that still grows, the waiter probes
    /// again.
    fn get_or_probe(
        &self,
        path: &Path,
        run: impl FnOnce() -> io::Result<VideoInfo>,
    ) -> io::Result<VideoInfo> {
        let stamp = FileStamp::read(path)?;
        let mut state = self.lock();
        // The stamp of the entry of `path` before the wait. An unchanged entry after the wait
        // tells that the running probe stored nothing: it panicked.
        let mut before_wait: Option<Option<FileStamp>> = None;
        loop {
            let cached = state
                .entries
                .get(path)
                .filter(|(cached_stamp, probed, at)| {
                    *cached_stamp == stamp && !self.timed_out_before(probed, *at)
                });
            if let Some((_, probed, _)) = cached {
                return rebuilt(probed);
            }
            let entry = state
                .entries
                .peek(path)
                .map(|(entry_stamp, _, _)| *entry_stamp);
            if !state.probing.contains(path) {
                if before_wait == Some(entry) {
                    return Err(io::Error::other("the running probe of the file failed"));
                }
                break;
            }
            before_wait = Some(entry);
            #[cfg(test)]
            {
                state.waiters += 1;
            }
            state = self
                .probed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
            #[cfg(test)]
            {
                state.waiters -= 1;
            }
        }
        state.probing.insert(path.to_path_buf());
        drop(state);
        let probing = Probing { cache: self, path };
        let probed = run().map_err(|error| (error.kind(), error.to_string()));
        let result = rebuilt(&probed);
        probing
            .cache
            .lock()
            .entries
            .put(path.to_path_buf(), (stamp, probed, Instant::now()));
        result
    }

    /// Whether `probed` is older than `timeout_retry` and tells nothing about the file: ffprobe
    /// gave no answer. `InvalidData` is the answer of ffprobe for a file that it cannot read.
    fn timed_out_before(&self, probed: &Probed, at: Instant) -> bool {
        matches!(probed, Err((kind, _)) if *kind != io::ErrorKind::InvalidData)
            && at.elapsed() >= self.timeout_retry
    }

    /// The success of `path` for a file that still has the stamp of the entry. The cache keeps
    /// its order.
    fn peek(&self, path: &Path) -> Option<VideoInfo> {
        let stamp = FileStamp::read(path).ok()?;
        let state = self.lock();
        let (cached_stamp, probed, _) = state.entries.peek(path)?;
        let info = probed.as_ref().ok()?;
        (*cached_stamp == stamp).then(|| info.clone())
    }

    /// If the file still has the stamp of the entry, clears `hardware` of the entry.
    fn mark_software(&self, path: &Path) {
        let Ok(stamp) = FileStamp::read(path) else {
            return;
        };
        if let Some((cached_stamp, Ok(info), _)) = self.lock().entries.peek_mut(path)
            && *cached_stamp == stamp
        {
            info.hardware = false;
        }
    }

    /// A thumbnail job that panicked leaves the entries usable.
    fn lock(&self) -> MutexGuard<'_, CacheState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Ends the probe of `path` also on an error or a panic: no caller waits forever.
struct Probing<'a> {
    cache: &'a ProbeCache,
    path: &'a Path,
}

impl Drop for Probing<'_> {
    fn drop(&mut self) {
        self.cache.lock().probing.remove(self.path);
        self.cache.probed.notify_all();
    }
}

fn invalid(text: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text.to_owned())
}

#[cfg(test)]
mod tests;
