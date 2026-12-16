//! The per-frame write of a loop: one Kitty animation per loop, and its placement.
//!
//! [`player::LoopPlayer`] calls these functions for one cell at a time and keeps the order, the
//! jobs, the byte cap of a pass and the terminal budget. An app calls
//! `LoopPlayer::send_frames` and `LoopPlayer::place` only on an open `screen::Update`, in the
//! same update as `Screen::write_frame`. The update saves the cursor before its first byte and
//! restores it at its end. A placement then does not move the cursor of a typed field, and the
//! loops and the stills land in one synchronized frame.

pub mod player;

use super::screen::{Placements, Screen};
use super::{DisplayOptions, KittyBackend, protocol};
use crate::pictures::motion::cell_loop::CellLoop;
use ratatui::layout::Rect;
use std::io::{self, Write};

/// Put the animation of `cell_loop` into `frame` when the terminal stores it, and keep its id.
///
/// Returns `None` when the cell shows its still, else whether the loop started now. `shown` is
/// false when the app hides its loops. `cells` gives the cells of the frame for the whole cells
/// of the still. A lost animation breaks the loop: the cell shows its still, and the loop goes
/// out again.
fn place_loop_frame(
    cell_loop: &mut CellLoop,
    screen: &Screen,
    frame: &mut Placements,
    shown: bool,
    cells: impl FnOnce((u16, u16)) -> Rect,
) -> Option<bool> {
    frame.keep(cell_loop.id);
    if !shown || !screen.stores(cell_loop.id) {
        cell_loop.placed = false;
        return None;
    }
    let started = !cell_loop.placed;
    cell_loop.placed = true;
    frame.place(cell_loop.id, cells(cell_loop.cells()));
    Some(started)
}

/// Send `cell_loop` as one Kitty animation under its id: the root image (`a=t`), each further
/// frame with its gap (`a=f`), then the endless run (`a=a`).
fn transmit_loop_to(
    graphics: KittyBackend,
    screen: &mut Screen,
    out: &mut impl Write,
    cell_loop: &CellLoop,
) -> io::Result<()> {
    let id = cell_loop.id;
    let Some(root) = cell_loop.frames.first() else {
        return Ok(());
    };
    graphics.transmit(out, (&root.image).into(), &hidden_frame(id))?;
    for (frame, picture) in cell_loop.frames.iter().enumerate().skip(1) {
        graphics.transmit_frame(out, (&picture.image).into(), id, cell_loop.gap_ms(frame))?;
    }
    protocol::animate_to(out, id, cell_loop.gap_ms(0))?;
    screen.record(id, cell_loop.bytes());
    Ok(())
}

/// The options of a loop frame: the image `id` without a placement, with the usage hint.
const fn hidden_frame(id: u32) -> DisplayOptions {
    DisplayOptions {
        id: Some(id),
        placement: None,
        cell_box: None,
        columns: None,
        rows: None,
        below_backgrounds: false,
        transmit_only: true,
        transient: true,
    }
}

#[cfg(test)]
mod tests {
    use super::{place_loop_frame, transmit_loop_to};
    use crate::pictures::jobs::thumbnail_cache::GridPicture;
    use crate::pictures::kitty::screen::{Placements, Screen};
    use crate::pictures::kitty::{KittyBackend, Transfer};
    use crate::pictures::motion::cell_loop::CellLoop;
    use image::{Rgba, RgbaImage};
    use ratatui::layout::Rect;
    use std::time::Duration;

    fn cell_loop() -> CellLoop {
        let frames: Vec<GridPicture> = [1, 2, 3]
            .map(|value| RgbaImage::from_pixel(2, 2, Rgba([value, 0, 0, 255])).into())
            .into();
        CellLoop::new(frames, &[Duration::from_millis(333); 3], 100)
    }

    #[test]
    fn animation_sends_one_image_with_frames() {
        let graphics = KittyBackend::new(Transfer::Direct).with_animations(true);
        let mut screen = Screen::default();
        let mut out = Vec::new();
        transmit_loop_to(graphics, &mut screen, &mut out, &cell_loop()).unwrap();
        let text = String::from_utf8_lossy(&out);
        assert_eq!(text.matches("a=t").count(), 1, "{text}");
        assert_eq!(text.matches("a=f").count(), 2, "{text}");
        assert_eq!(
            text.matches("N=1").count(),
            3,
            "the usage hint on each frame: {text}"
        );
        assert!(
            text.contains("a=a,q=2,i=100,s=3"),
            "the endless run: {text}"
        );
        assert!(screen.stores(100));
        assert!(!screen.stores(101));
    }

    #[test]
    fn lost_animation_shows_the_still() {
        let mut cell = cell_loop();
        let mut screen = Screen::default();
        let mut frame = Placements::default();
        let cells = |_| Rect::new(0, 0, 2, 1);
        assert_eq!(
            place_loop_frame(&mut cell, &screen, &mut frame, true, cells),
            None,
            "the animation is not stored"
        );
        screen.record(100, 48);
        assert_eq!(
            place_loop_frame(&mut cell, &screen, &mut frame, true, cells),
            Some(true)
        );
        assert!(cell.placed);
        assert_eq!(
            place_loop_frame(&mut cell, &screen, &mut frame, true, cells),
            Some(false)
        );
        assert_eq!(
            place_loop_frame(&mut cell, &screen, &mut frame, false, cells),
            None,
            "a hidden loop"
        );
        assert!(!cell.placed);
    }
}
