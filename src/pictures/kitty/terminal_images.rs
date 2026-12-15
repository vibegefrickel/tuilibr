//! The images that the terminal stores for the app, and the budget of their pixel bytes.

use lru::LruCache;
use std::collections::HashSet;

/// The RGBA bytes that the app leaves in the terminal at most.
///
/// Ghostty evicts pictures without a placement at 320 MB without a notice. The rest of 113 MiB
/// holds the transfers of one pass and a picture that an app sends without this record: 64 MiB
/// of RGB are 85 MiB of RGBA.
pub const TERMINAL_IMAGE_BUDGET: usize = 192 * 1024 * 1024;

/// The images that the terminal stores, newest last, with their pixel bytes. The app can place a
/// stored image again by its id (`a=p`).
#[derive(Debug)]
pub(crate) struct TerminalImages {
    stored: LruCache<u32, usize>,
    bytes: usize,
    budget: usize,
}

impl TerminalImages {
    /// An empty record that keeps at most `budget` pixel bytes. A test sets a small budget.
    pub(crate) fn new(budget: usize) -> Self {
        Self {
            stored: LruCache::unbounded(),
            bytes: 0,
            budget,
        }
    }

    /// The pixel bytes that the record keeps at most.
    pub(crate) const fn budget(&self) -> usize {
        self.budget
    }

    /// Record a transmitted image as the newest one.
    pub(crate) fn insert(&mut self, id: u32, bytes: usize) {
        self.remove(id);
        self.stored.put(id, bytes);
        self.bytes += bytes;
    }

    /// Forget `id` and its bytes, after a delete in the terminal.
    pub(crate) fn remove(&mut self, id: u32) {
        if let Some(bytes) = self.stored.pop(&id) {
            self.bytes -= bytes;
        }
    }

    /// True when the terminal stores `id`, so `a=p` can place it.
    pub(crate) fn contains(&self, id: u32) -> bool {
        self.stored.contains(&id)
    }

    /// The pixel bytes of the stored image `id`, or 0.
    pub(crate) fn bytes_of(&self, id: u32) -> usize {
        self.stored.peek(&id).copied().unwrap_or(0)
    }

    /// Make `id` the newest image.
    pub(crate) fn touch(&mut self, id: u32) {
        self.stored.promote(&id);
    }

    /// Forget every image, after a delete of all images.
    pub(crate) fn clear(&mut self) {
        self.stored.clear();
        self.bytes = 0;
    }

    /// The count of stored images, for a test.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn len(&self) -> usize {
        self.stored.len()
    }

    /// The pixel bytes of every stored image.
    pub(crate) const fn bytes(&self) -> usize {
        self.bytes
    }

    /// The stored ids, the oldest first.
    pub(crate) fn ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.stored.iter().rev().map(|(&id, _)| id)
    }

    /// The oldest ids that must go to fit the budget. An id in `keep` stays, and the search goes
    /// on past it, because a shown image can be older than a hidden one.
    pub(crate) fn over_budget(&mut self, keep: &HashSet<u32>) -> Vec<u32> {
        let mut excess = self.bytes.saturating_sub(self.budget);
        let mut dropped = Vec::new();
        for (&id, &bytes) in self.stored.iter().rev() {
            if excess == 0 {
                break;
            }
            if !keep.contains(&id) {
                excess = excess.saturating_sub(bytes);
                dropped.push(id);
            }
        }
        for &id in &dropped {
            self.remove(id);
        }
        dropped
    }
}

#[cfg(test)]
mod tests {
    use super::TerminalImages;

    #[test]
    fn counts_bytes_newest_last() {
        let mut images = TerminalImages::new(10);
        images.insert(1, 4);
        images.insert(2, 4);
        images.insert(3, 4);
        assert_eq!((images.len(), images.bytes()), (3, 12));
        images.touch(1);
        let keep = std::collections::HashSet::from([3]);
        assert_eq!(
            images.over_budget(&keep),
            vec![2],
            "the oldest one that no cell shows"
        );
        assert_eq!(images.bytes(), 8);
        images.insert(1, 6);
        assert_eq!(
            (images.len(), images.bytes()),
            (2, 10),
            "a second insert replaces"
        );
        images.remove(9);
        images.clear();
        assert_eq!((images.len(), images.bytes()), (0, 0));
    }

    #[test]
    fn trim_skips_older_shown_image() {
        let mut images = TerminalImages::new(10);
        images.insert(1, 4);
        images.insert(2, 4);
        images.insert(3, 4);
        let keep = std::collections::HashSet::from([1]);
        assert_eq!(images.over_budget(&keep), vec![2]);
        assert!(images.contains(1));
        assert_eq!(images.bytes(), 8);
    }
}
