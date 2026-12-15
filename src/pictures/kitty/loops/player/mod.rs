//! The loop player: which loops of a screen play, their jobs, their frames and the next wake.
//!
//! The app names each box that can loop with [`LoopPlayer::show`], in the order of the screen,
//! one time per frame. The player starts the jobs through a spawn function of the app, keeps the
//! frames of a finished job, sends each loop as one Kitty animation and places it. The terminal
//! plays the frames. The app owns the threads, the channel of the results and the decode. The
//! key `K` is a box of the app: a grid cell, or an attachment in a box size. An app on a terminal
//! that does not play animations (`KittyBackend::animates`) calls no `show`: its boxes keep their
//! stills.
//!
//! The rules of the player (`docs/pictures.md`, "The loop player"):
//!
//! 1. **The caps.** [`LoopLimits::max_jobs`] caps the running jobs. [`LoopLimits::max_loops`]
//!    is an optional cap on the loops that play or decode together. Without it, every box on
//!    screen loops.
//! 2. **On screen only.** A box that the frame does not show is hidden. [`LoopPlayer::drop_hidden`]
//!    cancels its job and moves its ids to the stale list.
//! 3. **The results.** A loop needs at least 2 frames, else the box fails. A result of a job that
//!    no longer runs goes away.
//! 4. **The budget.** A loop above the budget of the terminal moves its ids to the stale list,
//!    and its box keeps the still until it leaves the screen.
//! 5. **The wake.** [`LoopPlayer::next_wake`] is zero while a loop waits for its transfer or its
//!    first placement. A loop that [`LoopPlayer::send_frames`] held back because stills wait gives
//!    no zero wake: it wakes after [`HOLD_WAKE`]. A playing loop needs no wake.
//! 6. **The terminal player.** The terminal plays each loop as one Kitty animation under one id.
//! 7. **The order.** The jobs start in the order of `show`, the order of the screen.
//!
//! Two gates keep the cores for the stills: the app calls [`LoopPlayer::start_jobs`] only when
//! no still decodes, and [`LoopPlayer::cancel_jobs`] stops the jobs when new stills wait. A loop
//! also waits for its transfer while stills of the last pass wait. [`LoopPlayer::is_decoding`]
//! tells whether a job runs for a box.

mod job;
#[cfg(test)]
mod tests;

pub use job::{LoopOutcome, LoopResult, LoopTicket, run_caught_with};

use super::{place_loop_frame, transmit_loop_to};
use crate::pictures::jobs::thumbnail_cache::GridPicture;
use crate::pictures::kitty::screen::{Placements, Screen, Update};
use crate::pictures::kitty::{EMIT_PASS_BYTES, KittyBackend};
use crate::pictures::motion::clock::CellLoop;
use crate::pictures::motion::loop_ids::LoopIds;
use job::MIN_FRAMES;
use ratatui::layout::Rect;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::hash::Hash;
use std::io::{self, Write};
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The wake of a loop that waits behind stills: one frame at 12 fps, so the app does not spin
/// while the stills go out, and a hold that ends in the same pass costs 83 ms at most.
pub const HOLD_WAKE: Duration = Duration::from_millis(83);

/// The caps of the player, so each app sets its own load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoopLimits {
    /// The most jobs that run at a time. A job waits for ffmpeg most of the time. A cancelled job
    /// counts until its result comes back.
    pub max_jobs: usize,
    /// The most loops that play or decode at a time. `None` loops every box on screen.
    pub max_loops: Option<usize>,
}

impl Default for LoopLimits {
    /// 4 jobs, as many as the thumbnail decodes, and no cap on the loops: 30 loops of a grid
    /// take about 3 % of one core (measured).
    fn default() -> Self {
        Self {
            max_jobs: 4,
            max_loops: None,
        }
    }
}

/// A running job and the flag that stops its decode.
struct Job {
    number: u64,
    cancel: Arc<AtomicBool>,
}

/// The loops of the boxes on screen and their jobs.
pub struct LoopPlayer<K> {
    limits: LoopLimits,
    ids: LoopIds,
    loops: HashMap<K, CellLoop>,
    running: HashMap<K, Job>,
    /// The jobs that a forget or a clear cancelled. Each one counts for the caps until its result
    /// comes back or its thread drops the cancel flag, because its ffmpeg still runs.
    cancelled: Vec<Job>,
    /// The boxes without a loop until a forget.
    failed: HashSet<K>,
    /// The boxes above the budget of the terminal, until they leave the screen.
    over_budget: HashSet<K>,
    /// The boxes of this frame, in the order of the screen.
    shown: Vec<K>,
    /// The play flag of each box of this frame.
    play: HashMap<K, bool>,
    /// The ids of the loops that left. The next flush deletes them.
    stale: Vec<u32>,
    /// The playing boxes whose transfer the last `send_frames` held back because stills waited.
    /// `begin_frame` empties it, so it holds the hold of this frame only.
    held: HashSet<K>,
    /// The number of the last job, so a result lands only for the job that still runs. It only
    /// goes up, so a job of the time before a [`LoopPlayer::clear`] has an old number too.
    jobs: u64,
}

impl<K> fmt::Debug for LoopPlayer<K> {
    /// The counts, not the frames: a loop holds megabytes of pixels.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoopPlayer")
            .field("limits", &self.limits)
            .field("loops", &self.loops.len())
            .field("running", &self.running.len())
            .field("cancelled", &self.cancelled.len())
            .field("failed", &self.failed.len())
            .field("over_budget", &self.over_budget.len())
            .field("shown", &self.shown.len())
            .field("stale", &self.stale.len())
            .field("held", &self.held.len())
            .finish_non_exhaustive()
    }
}

/// A quit during a decode ends the ffmpeg runs within their poll time.
impl<K> Drop for LoopPlayer<K> {
    fn drop(&mut self) {
        self.cancel_jobs();
    }
}

impl<K> LoopPlayer<K> {
    /// Sets the cancel flag of every running job, for example when new stills need the cores.
    /// The jobs count for the caps until their results come back.
    pub fn cancel_jobs(&self) {
        self.running
            .values()
            .for_each(|job| job.cancel.store(true, Ordering::Relaxed));
    }
}

impl<K: Clone + Eq + Hash> LoopPlayer<K> {
    /// A player whose loops take their Kitty ids from `ids`, outside the ids of the stills.
    pub fn new(ids: Range<u32>, limits: LoopLimits) -> Self {
        Self {
            limits,
            ids: LoopIds::new(ids),
            loops: HashMap::new(),
            running: HashMap::new(),
            cancelled: Vec::new(),
            failed: HashSet::new(),
            over_budget: HashSet::new(),
            shown: Vec::new(),
            play: HashMap::new(),
            stale: Vec::new(),
            held: HashSet::new(),
            jobs: 0,
        }
    }

    /// Starts a frame. The boxes of the last frame go, and the app names the boxes of this frame
    /// with [`Self::show`].
    pub fn begin_frame(&mut self) {
        self.shown.clear();
        self.play.clear();
        self.held.clear();
    }

    /// The box `key` is on screen in this frame. With `play` false (a dimmed pane, an overlay),
    /// the box keeps its loop, shows its still and starts no job. A second call for the same key
    /// keeps its first place in the order and plays when one of the calls plays.
    pub fn show(&mut self, key: K, play: bool) {
        match self.play.entry(key) {
            Entry::Occupied(mut entry) => *entry.get_mut() |= play,
            Entry::Vacant(entry) => {
                self.shown.push(entry.key().clone());
                entry.insert(play);
            }
        }
    }

    /// Puts the animation of `key` into `frame` when the terminal stores it. Returns `None` when
    /// the box shows its still, else whether the loop started now.
    pub fn place(
        &mut self,
        key: &K,
        screen: &Screen,
        frame: &mut Placements,
        cells: impl FnOnce((u16, u16)) -> Rect,
    ) -> Option<bool> {
        let play = self.plays(key);
        let cell = self.loops.get_mut(key)?;
        place_loop_frame(cell, screen, frame, play, cells)
    }

    /// The loops, the jobs and the marks of the boxes that this frame does not show go. Their ids
    /// leave the terminal at the next flush. A failure lasts one visit: a key can name another
    /// file later (a grid index), and a missing program can come. The cost is one hash lookup per
    /// loop, job and mark.
    pub fn drop_hidden(&mut self) {
        let play = std::mem::take(&mut self.play);
        self.forget_where(|key| !play.contains_key(key));
        self.play = play;
    }

    /// Starts the jobs of the playing boxes without a loop in the order of the screen, within
    /// the caps. `spawn` runs the job of a ticket and returns false when it cannot, which marks
    /// the box failed. Call it only when no still decodes.
    pub fn start_jobs(&mut self, mut spawn: impl FnMut(LoopTicket<K>) -> bool) {
        self.fail_dropped_jobs();
        for index in 0..self.shown.len() {
            if !self.has_room() {
                return;
            }
            let Some(key) = self.shown.get(index) else {
                return;
            };
            if !self.plays(key) || !self.wants_job(key) {
                continue;
            }
            let key = key.clone();
            let ticket = self.ticket(key.clone());
            if !spawn(ticket) {
                self.running.remove(&key);
                self.failed.insert(key);
            }
        }
    }

    /// Keeps the frames of a job that still runs.
    pub fn ready(&mut self, result: LoopResult<K>) {
        let LoopResult {
            key,
            number,
            outcome,
            ..
        } = result;
        self.cancelled.retain(|job| job.number != number);
        let runs = self
            .running
            .get(&key)
            .is_some_and(|job| job.number == number);
        if !runs {
            return;
        }
        self.running.remove(&key);
        match outcome {
            LoopOutcome::Frames(frames, delays) if frames.len() >= MIN_FRAMES => {
                self.insert(key, frames, &delays);
            }
            LoopOutcome::Frames(..) | LoopOutcome::Failed => {
                self.failed.insert(key);
            }
            LoopOutcome::Cancelled => {}
        }
    }

    /// Sends the frames that the terminal does not store, for the loops of this frame in the
    /// order of the screen, within the byte cap of the pass, and keeps the ids of every loop in
    /// `frame`.
    ///
    /// `kept_bytes` is the bytes of the stills on screen. A loop above the budget of the
    /// terminal goes to the stale list, and its box keeps the still. A box that does not play
    /// sends nothing, and no loop goes out while stills of the last pass wait. The player keeps
    /// such a hold until the next `begin_frame`, so `needs_send` and `next_wake` give no zero
    /// wake for it.
    pub fn send_frames<W: Write + ?Sized>(
        &mut self,
        update: &mut Update<'_, W>,
        screen: &mut Screen,
        backend: KittyBackend,
        frame: &mut Placements,
        kept_bytes: usize,
    ) -> io::Result<()> {
        let stills_wait = !screen.waiting().is_empty();
        self.held.clear();
        // Every stored loop of the frame counts before the first send, so a loop that waits in
        // front of a stored one cannot push the terminal above its budget.
        let mut kept = self
            .shown
            .iter()
            .filter_map(|key| self.loops.get(key))
            .filter(|cell| is_stored(cell, screen))
            .fold(kept_bytes, |sum, cell| sum.saturating_add(cell.bytes()));
        for key in &self.shown {
            let Some(cell) = self.loops.get(key) else {
                continue;
            };
            frame.keep(cell.id);
            if is_stored(cell, screen) {
                continue;
            }
            let bytes = cell.bytes();
            let play = self.play.get(key).copied().unwrap_or(false);
            if !play {
                continue;
            }
            if stills_wait {
                self.held.insert(key.clone());
                continue;
            }
            if update.pixel_bytes() >= EMIT_PASS_BYTES {
                continue;
            }
            if kept.saturating_add(bytes) > screen.budget() {
                self.over_budget.insert(key.clone());
                continue;
            }
            transmit_loop_to(backend, screen, update, cell)?;
            update.add_pixel_bytes(bytes);
            kept = kept.saturating_add(bytes);
        }
        let over = std::mem::take(&mut self.over_budget);
        self.retire_loops(|key| over.contains(key));
        self.over_budget = over;
        Ok(())
    }

    /// The ids that the next flush deletes. An app that wiped the terminal drops them.
    pub fn take_stale(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.stale)
    }

    /// True when a playing loop of this frame waits for its transfer or its first placement.
    ///
    /// A loop that `send_frames` held back because stills wait does not count: the app draws
    /// again for the stills, and [`Self::next_wake`] wakes it after [`HOLD_WAKE`].
    pub fn needs_send(&self) -> bool {
        self.shown
            .iter()
            .filter(|key| self.plays(key) && !self.held.contains(*key))
            .filter_map(|key| self.loops.get(key))
            .any(|cell| !cell.placed)
    }

    /// The time to the next draw that a loop needs. Zero when a loop waits for its transfer or
    /// its first placement, [`HOLD_WAKE`] for a loop that waits behind stills, else `None`: the
    /// terminal plays the animations alone.
    pub fn next_wake(&self) -> Option<Duration> {
        if self.needs_send() {
            Some(Duration::ZERO)
        } else {
            (!self.held.is_empty()).then_some(HOLD_WAKE)
        }
    }

    /// Drops every loop, job, failure and budget mark, and the boxes of the last frame, for a
    /// new list or a new box size. The ids of the loops go to the stale list, and the results of
    /// the old jobs go away. A `start_jobs` before the next frame starts no job.
    pub fn clear(&mut self) {
        self.cancel_jobs();
        self.cancelled
            .extend(self.running.drain().map(|(_, job)| job));
        let stale = &mut self.stale;
        self.loops.drain().for_each(|(_, cell)| stale.push(cell.id));
        self.failed.clear();
        self.over_budget.clear();
        self.shown.clear();
        self.play.clear();
        self.held.clear();
    }

    /// The loops, the jobs and the marks of the keys where `forget` is true go, for example when
    /// their file changed. Such a box can loop again.
    pub fn forget_where(&mut self, mut forget: impl FnMut(&K) -> bool) {
        self.retire_loops(&mut forget);
        for (_, job) in self.running.extract_if(|key, _| forget(key)) {
            job.cancel.store(true, Ordering::Relaxed);
            self.cancelled.push(job);
        }
        self.failed.retain(|key| !forget(key));
        self.over_budget.retain(|key| !forget(key));
        self.held.retain(|key| !forget(key));
    }

    /// The loops of the keys where `gone` is true go, and their ids go to the stale list.
    fn retire_loops(&mut self, mut gone: impl FnMut(&K) -> bool) {
        let stale = &mut self.stale;
        self.loops.retain(|key, cell| {
            let keep = !gone(key);
            if !keep {
                stale.push(cell.id);
            }
            keep
        });
    }

    /// The terminal deleted every placement. The next frame places each loop again.
    pub fn forget_placements(&mut self) {
        self.loops.values_mut().for_each(|cell| cell.placed = false);
    }

    /// True while a job runs or a cancelled job did not report, so the run loop polls for its
    /// result.
    pub fn pending(&self) -> bool {
        !self.running.is_empty() || !self.cancelled.is_empty()
    }

    /// True while a job decodes the loop of `key`, so a test or the app sees which boxes started.
    /// A job of [`Self::cancel_jobs`] counts until its result comes back. A forget frees the box
    /// at once, and its cancelled job holds only its slot of the caps.
    pub fn is_decoding(&self, key: &K) -> bool {
        self.running.contains_key(key)
    }

    /// True when the loop of `key` shows a frame now.
    pub fn is_playing(&self, key: &K) -> bool {
        self.loops.get(key).is_some_and(|cell| cell.placed)
    }

    /// The Kitty id of the loop of `key` as a slice, empty without a loop.
    pub fn ids_of(&self, key: &K) -> &[u32] {
        self.loops
            .get(key)
            .map_or(&[], |cell| std::slice::from_ref(&cell.id))
    }

    /// True when the box `key` plays in this frame.
    fn plays(&self, key: &K) -> bool {
        self.play.get(key).copied().unwrap_or(false)
    }

    /// True while a job can start within the caps. A cancelled job still counts.
    fn has_room(&self) -> bool {
        let jobs = self.running.len() + self.cancelled.len();
        jobs < self.limits.max_jobs
            && self
                .limits
                .max_loops
                .is_none_or(|max| self.loops.len() + jobs < max)
    }

    /// True for a box without a loop, a job, a failure or a budget mark.
    fn wants_job(&self, key: &K) -> bool {
        !self.loops.contains_key(key)
            && !self.running.contains_key(key)
            && !self.failed.contains(key)
            && !self.over_budget.contains(key)
    }

    /// Marks the boxes failed whose ticket and result the app dropped without a `ready`. Only the
    /// player still holds the cancel flag of such a job.
    fn fail_dropped_jobs(&mut self) {
        // A cancelled job whose thread ended frees its slot also without a result.
        self.cancelled
            .retain(|job| Arc::strong_count(&job.cancel) > 1);
        let failed = &mut self.failed;
        self.running.retain(|key, job| {
            let alive = Arc::strong_count(&job.cancel) > 1;
            if !alive {
                failed.insert(key.clone());
            }
            alive
        });
    }

    /// A ticket for a new job of `key`, which counts as running from now on.
    fn ticket(&mut self, key: K) -> LoopTicket<K> {
        self.jobs += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        self.running.insert(
            key.clone(),
            Job {
                number: self.jobs,
                cancel: Arc::clone(&cancel),
            },
        );
        LoopTicket::new(key, self.jobs, cancel)
    }

    /// A loop of `frames` under a free id. The id skips the ids of the loops and the ids that
    /// wait for their delete. If the range has no free id, the loop fails.
    fn insert(&mut self, key: K, frames: Vec<GridPicture>, delays: &[Duration]) {
        let (loops, stale) = (&self.loops, &self.stale);
        let id = self.ids.allocate(1, |run| {
            loops
                .values()
                .map(|cell| &cell.id)
                .chain(stale)
                .any(|id| run.contains(id))
        });
        let Some(id) = id else {
            self.failed.insert(key);
            return;
        };
        if let Some(old) = self.loops.insert(key, CellLoop::new(frames, delays, id)) {
            self.stale.push(old.id);
        }
    }
}

/// True when the terminal holds the animation of `cell`: it is placed, or the screen stores it.
fn is_stored(cell: &CellLoop, screen: &Screen) -> bool {
    cell.placed || screen.stores(cell.id)
}
