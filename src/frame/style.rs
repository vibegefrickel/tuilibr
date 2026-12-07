//! The styles that the panes, the list and the bar share. One rule for a highlighted row: one
//! ground, one text tone, the name bold and the rest regular. A second tone or a dim on the ground
//! does not read: on a light ground, dark text and light text cannot both have contrast.

use ratatui::style::{Color, Modifier, Style};
use std::sync::atomic::{AtomicU32, Ordering};

/// The marker of `GROUND` for no known ground. An RGB value uses only the low 24 bits.
const NO_GROUND: u32 = u32::MAX;

/// The background colour of the terminal as `0xRRGGBB`, or `NO_GROUND`.
static GROUND: AtomicU32 = AtomicU32::new(NO_GROUND);

/// The ground of one test, so the tests that set the ground also run under plain `cargo test`.
///
/// `cargo test` runs the tests as threads of one process, and the ground is one value of that
/// process. The guard holds a lock until it drops, and the drop resets the ground to `None`.
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug)]
pub struct GroundGuard(
    #[expect(dead_code, reason = "the guard holds the lock until its drop")]
    std::sync::MutexGuard<'static, ()>,
);

#[cfg(any(test, feature = "test-support"))]
impl Drop for GroundGuard {
    /// The ground goes back to `None` before the lock opens.
    fn drop(&mut self) {
        set_ground(None);
    }
}

/// Sets the ground for one test and returns its guard. A second test waits until the guard of
/// the first one drops. A call while the guard lives can change the ground.
#[cfg(any(test, feature = "test-support"))]
pub fn test_ground(rgb: Option<[u8; 3]>) -> GroundGuard {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let lock = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    set_ground(rgb);
    GroundGuard(lock)
}

/// Sets the background colour of the terminal (OSC 11). The start query of `terminal` sets it,
/// so an app calls this only when it asks the terminal itself.
pub fn set_ground(rgb: Option<[u8; 3]>) {
    let value = rgb.map_or(NO_GROUND, |[r, g, b]| u32::from_be_bytes([0, r, g, b]));
    GROUND.store(value, Ordering::Relaxed);
}

/// The background colour of the terminal as an explicit RGB, for the ground of an overlay box.
///
/// `None` when the terminal did not answer. The ground looks like the default ground, but a
/// picture under the cells (`Layer::UnderCells` of the pictures) does not show through it.
pub fn ground() -> Option<Color> {
    let value = GROUND.load(Ordering::Relaxed);
    let [_, r, g, b] = value.to_be_bytes();
    (value != NO_GROUND).then_some(Color::Rgb(r, g, b))
}

/// The accent of the frame: the colour of everything active, the ground of the selected row, the
/// box of the pane with the focus and the pill.
///
/// It is the bright white of the palette (slot 15). On a dark theme, the block is the brightest
/// thing on the screen, and the dark text on it has full contrast. The terminal multiplexer draws
/// its active tab in the same colour. The value is fixed: only the theme of the terminal changes
/// it.
pub const fn accent() -> Color {
    Color::White
}

/// An active label, prompt or frame: the accent in bold, so that it reads as the active state
/// on a plain row.
pub const fn accent_bold() -> Style {
    Style::new().fg(accent()).add_modifier(Modifier::BOLD)
}

/// A heading of a section, as the help box draws it: yellow in bold. A heading is no active
/// state, so it takes no accent.
pub const fn heading() -> Style {
    Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD)
}

/// The colour of `dim`, for a const palette of an app: the dark gray of the palette (slot 8).
pub const fn dim_color() -> Color {
    Color::DarkGray
}

/// The colour of `alert`, for a const palette of an app: the red of the palette (slot 1).
pub const fn alert_color() -> Color {
    Color::Red
}

/// Secondary text: timestamps, hints, separators.
pub const fn dim() -> Style {
    Style::new().fg(dim_color())
}

/// A status note in the omnibox.
pub const fn note() -> Style {
    Style::new().fg(Color::Gray)
}

/// An alert in the omnibox.
pub const fn alert() -> Style {
    Style::new().fg(alert_color())
}

/// The selected row in a focused pane: the dark of the palette on the accent.
///
/// It is not reverse video: reverse video takes the bright text colour as the ground, which is
/// brighter than the rest of the screen.
pub const fn selection() -> Style {
    Style::new().fg(Color::Black).bg(accent())
}

/// The selected row in the pane without the focus: the dark gray of the palette (slot 8) as the
/// ground with the normal text, so that the row stays visible but does not catch the eye.
///
/// The dim of the pane makes it fainter. The box of a pane without the focus takes the same dark
/// gray.
pub const fn unfocused_selection() -> Style {
    Style::new().bg(Color::DarkGray)
}

/// Secondary text (the second row, the markers, a faint name): dim on a plain row, and the one text
/// tone of the ground on a selected row.
///
/// There the weight makes the hierarchy, because a dimmed or gray second tone has no contrast on
/// the ground. The focus of the pane does not change the style.
pub const fn secondary(selected: bool) -> Style {
    if selected { Style::new() } else { dim() }
}

/// The unread count as a pill on the right edge of a row: the dark of the palette on the normal
/// green (slot 2), the dimmer of the two greens.
///
/// A count is a mark, not the active state, so it takes no accent and reads on every row ground.
pub const fn pill() -> Style {
    Style::new()
        .fg(Color::Black)
        .bg(Color::Green)
        .add_modifier(Modifier::BOLD)
}

/// The ground of the bar, as the status line of vim: the black of the palette with the secondary
/// text colour on it.
///
/// A theme sets the black a step above the background. The bar does not take the bright black,
/// because most palettes use it for dimmed text, and text on it has no contrast.
pub(super) const fn bar() -> Style {
    Style::new().fg(Color::Gray).bg(Color::Black)
}
