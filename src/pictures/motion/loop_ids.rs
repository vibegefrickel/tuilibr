//! The Kitty image ids of the loops, inside a range that the app gives.
//!
//! The app owns the id space: its stills and its other images take ids outside the range. The
//! counter runs up through the range and wraps to its start. It skips the ids that the app still
//! uses. This matters only after the counter wraps.

use std::ops::Range;

/// The counter of the loop ids inside the range of the app.
#[derive(Debug, Clone)]
pub struct LoopIds {
    range: Range<u32>,
    next_id: u32,
}

impl LoopIds {
    /// A counter that starts at the start of `range`. The ids stay below the end of `range`.
    pub const fn new(range: Range<u32>) -> Self {
        let next_id = range.start;
        Self { range, next_id }
    }

    /// A free id, or `None` when the range has no free id.
    ///
    /// If the id belongs to a shown loop or to a loop that waits for its delete, `used` gives
    /// true. The search stops after one full pass through the range.
    pub fn allocate(&mut self, used: impl Fn(u32) -> bool) -> Option<u32> {
        for _ in self.range.clone() {
            let id = self.next_id;
            self.next_id = if id.saturating_add(1) >= self.range.end {
                self.range.start
            } else {
                id + 1
            };
            if !used(id) {
                return Some(id);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::LoopIds;

    /// The range of an app whose thumbnails count up from 1 and whose video frame is
    /// `u32::MAX - 1`.
    const RANGE: std::ops::Range<u32> = (1 << 31)..u32::MAX - 1;

    #[test]
    fn ids_follow_each_other() {
        let mut ids = LoopIds::new(RANGE);
        assert_eq!(ids.allocate(|_| false), Some(1 << 31));
        assert_eq!(ids.allocate(|_| false), Some((1 << 31) + 1));
    }

    #[test]
    fn a_range_without_a_free_id_gives_none() {
        assert_eq!(
            LoopIds::new(10..10).allocate(|_| false),
            None,
            "an empty range"
        );
        let mut ids = LoopIds::new(10..14);
        assert_eq!(ids.allocate(|_| true), None, "every id is used");
        assert_eq!(ids.allocate(|id| id != 12), Some(12));
    }

    #[test]
    fn wrapped_ids_skip_live_loops() {
        let mut ids = LoopIds::new(RANGE);
        let live = ids.allocate(|_| false).expect("an id");
        // The last id of the range is `MAX - 2`, because `MAX - 1` is the video frame.
        ids.next_id = u32::MAX - 2;
        assert_eq!(ids.allocate(|_| false), Some(u32::MAX - 2));
        assert_eq!(
            ids.allocate(|id| id == live),
            Some(live + 1),
            "the wrap skips the live loop"
        );
    }
}
