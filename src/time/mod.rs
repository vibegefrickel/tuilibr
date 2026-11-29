//! The texts of time that the apps share, and the clock of the bar.
//!
//! `age` gives the relative age of a time: `3 hours ago`. `bar_time`, `bar_date` and `clock` give
//! the date and the time of the status bar. `media_length` gives the length of a recording or a
//! video. `MinuteClock` tells an idle app when the bar shows an old minute. `Spoken` reads a
//! spoken date and time from a line of free text, as in `Bern tomorrow around 11`. `ClockWord`
//! and `Meridiem` read one clock word, as in `9:30` or `1pm`. The module has no
//! feature gate, because the frame-only build of an app uses it too.

mod age;
mod clock_word;
mod minute;
mod spoken;
mod text;

pub use age::{AgeStyle, age, age_in};
pub use clock_word::{ClockWord, Meridiem};
pub use minute::MinuteClock;
pub use spoken::{Anchor, Spoken};
pub use text::{LengthStyle, bar_date, bar_time, clock, media_length};

#[cfg(test)]
mod tests;
