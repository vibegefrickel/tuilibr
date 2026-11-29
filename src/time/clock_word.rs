//! One clock word, as in `9`, `09:30`, `1pm` or `12am`, and the separate `am` or `pm` word.

use std::ops::RangeInclusive;

use jiff::civil::Time;

/// The half of the day after a 12-hour time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Meridiem {
    /// `am`: the hours before noon.
    Am,
    /// `pm`: the hours from noon.
    Pm,
}

impl Meridiem {
    /// Reads `am` or `pm` without case, so that a parser can read the word after a clock word.
    #[must_use]
    pub const fn parse(word: &str) -> Option<Self> {
        if word.eq_ignore_ascii_case("am") {
            Some(Self::Am)
        } else if word.eq_ignore_ascii_case("pm") {
            Some(Self::Pm)
        } else {
            None
        }
    }

    /// Gives the 24-hour value of a 12-hour time. `12am` is 0 and `12pm` is 12. An hour outside
    /// 1 to 12 gives `None`, so that `13pm` is no time.
    #[must_use]
    pub const fn twenty_four_hours(self, hour: u8) -> Option<u8> {
        if hour == 0 || hour > 12 {
            return None;
        }
        Some(hour % 12 + if matches!(self, Self::Pm) { 12 } else { 0 })
    }
}

/// The shape of one clock word: `H`, `HH`, `H:MM` or `HH:MM`, with an optional attached `am` or
/// `pm`. The values can be out of range, so that a caller can read `24:00` as the end of a day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockWord {
    /// The hour as written, from 0 to 99.
    pub hour: u8,
    /// The minute as written, from 0 to 99. A word without a colon has 0.
    pub minute: u8,
    /// The `am` or `pm` that is part of the word, as in `1pm`.
    pub meridiem: Option<Meridiem>,
}

impl ClockWord {
    /// Reads the clock shape of `text`. A word of another shape gives `None`, so that it stays
    /// text.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let (body, meridiem) = match text
            .len()
            .checked_sub(2)
            .and_then(|at| text.split_at_checked(at))
        {
            Some((body, suffix)) if Meridiem::parse(suffix).is_some() => {
                (body, Meridiem::parse(suffix))
            }
            _ => (text, None),
        };
        let (hour, minute) = body.split_once(':').unwrap_or((body, "00"));
        if !digits(hour, 1..=2) || !digits(minute, 2..=2) {
            return None;
        }
        Some(Self {
            hour: hour.parse().ok()?,
            minute: minute.parse().ok()?,
            meridiem,
        })
    }

    /// Gives the time of the word. `spoken` is the separate `am` or `pm` word after it, and the
    /// attached one wins. A value out of range gives `None`, so that `25:00` and `13pm` are no
    /// time. `24:00` is no time either: the end of a day is a rule of the caller.
    #[must_use]
    pub fn time(self, spoken: Option<Meridiem>) -> Option<Time> {
        let hour = match self.meridiem.or(spoken) {
            Some(meridiem) => meridiem.twenty_four_hours(self.hour)?,
            None => self.hour,
        };
        let hour = i8::try_from(hour).ok()?;
        let minute = i8::try_from(self.minute).ok()?;
        Time::new(hour, minute, 0, 0).ok()
    }
}

/// Tells if `part` has only ASCII digits and a length in `sizes`, so that a number fits its type.
pub(super) fn digits(part: &str, sizes: RangeInclusive<usize>) -> bool {
    sizes.contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_digit())
}
