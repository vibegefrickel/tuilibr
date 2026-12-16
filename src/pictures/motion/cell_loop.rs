//! The loop of one cell: its padded frames, its Kitty id and the gaps that the terminal plays.

use crate::pictures::jobs::thumbnail_cache::GridPicture;
use std::time::Duration;

/// The gap of a frame without a delay: 83 ms, one frame at the highest loop rate of 12 fps
/// (`loop_frames::MAX_LOOP_FPS`).
const DEFAULT_GAP_MS: u32 = 83;

/// The loop of one visible cell, which the terminal plays as one Kitty animation under `id`.
#[derive(Debug)]
pub struct CellLoop {
    /// The padded frames in the order of the loop.
    pub frames: Vec<GridPicture>,
    /// The Kitty id of the animation.
    pub id: u32,
    /// The gaps of the frames in milliseconds, at least 1.
    gaps_ms: Vec<u32>,
    /// True while the terminal shows the loop. False while the cell shows its still.
    pub placed: bool,
}

impl CellLoop {
    /// The loop of `frames` with their `delays` under the Kitty id `id`.
    pub fn new(frames: Vec<GridPicture>, delays: &[Duration], id: u32) -> Self {
        let gaps_ms = delays
            .iter()
            .map(|delay| u32::try_from(delay.as_millis()).unwrap_or(u32::MAX).max(1))
            .collect();
        Self {
            frames,
            id,
            gaps_ms,
            placed: false,
        }
    }

    /// The RGBA bytes of all frames, for the terminal budget.
    pub fn bytes(&self) -> usize {
        self.frames
            .iter()
            .map(|frame| frame.image.as_raw().len())
            .sum()
    }

    /// The gap of `frame` in milliseconds. A frame without a delay shows for 83 ms.
    pub fn gap_ms(&self, frame: usize) -> u32 {
        self.gaps_ms.get(frame).copied().unwrap_or(DEFAULT_GAP_MS)
    }

    /// The whole cells of each frame: the cells of the still.
    pub fn cells(&self) -> (u16, u16) {
        self.frames.first().map_or((1, 1), |frame| frame.cells)
    }
}

#[cfg(test)]
mod tests {
    use super::CellLoop;
    use crate::pictures::jobs::thumbnail_cache::GridPicture;
    use image::RgbaImage;
    use std::time::Duration;

    fn picture() -> GridPicture {
        RgbaImage::new(2, 2).into()
    }

    #[test]
    fn frame_without_delay_shows_83_ms() {
        let delays = [Duration::from_millis(333)];
        let cell = CellLoop::new(vec![picture(), picture()], &delays, 100);
        assert_eq!(cell.id, 100);
        assert_eq!(cell.gap_ms(0), 333);
        assert_eq!(cell.gap_ms(1), 83);
        assert!(!cell.placed);
    }

    #[test]
    fn a_zero_delay_becomes_one_millisecond() {
        let cell = CellLoop::new(vec![picture()], &[Duration::ZERO], 7);
        assert_eq!(cell.gap_ms(0), 1);
    }
}
