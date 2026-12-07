//! The parser of a spoken date and time in a line of free text, as in `Bern tomorrow around 11`.
//!
//! The keywords match whole words without case, in English and German. The parser never reads
//! the clock: the caller gives the date of today.

mod words;

use jiff::civil::{Date, Time};

use words::{
    WEEKDAYS, anchor_lead, is_hour_word, month_number, relative_days, same_word, short_number,
    weekday_phrase,
};

use super::clock_word::{ClockWord, Meridiem, digits};

/// How the time binds the trip: at the time, around the time or not later than the time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Anchor {
    /// At the time: `at 11`, `um 11`, `from 11`, `ab 11` or a time without a word.
    #[default]
    At,
    /// Around the time: `around 11`, `about 11`, `gegen 11`, `ca. 11`, `~11`.
    Around,
    /// Arrive by the time: `by 11`, `arrive by 11`, `bis 11`, `an 11`.
    By,
}

/// The date, the time and the other words of a line, so that an app reads one field.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spoken {
    /// The date of the line, or `None` without a date word.
    pub date: Option<Date>,
    /// The time of the line, or `None` without a time phrase.
    pub time: Option<Time>,
    /// The anchor word before the time. It is `At` without a time.
    pub anchor: Anchor,
    /// The words that are no date and no time, in their order, with single spaces.
    pub rest: String,
}

impl Spoken {
    /// Reads the date, the time and the anchor from `line`, so that the other words stay as the
    /// rest. A date without a year that is before `today` goes to the next year. A bare hour is
    /// a time only at the start of the line or after a date, so that `Raum 3` stays text. A bare
    /// number that is no hour stays text too, as in `42 Wall Street`. A date or a time that does
    /// not exist, or a second date or time, is an error with its text.
    ///
    /// # Errors
    ///
    /// Gives the error text for a date or a time that does not exist, and for a second date or
    /// a second time in the line.
    pub fn parse(line: &str, today: Date) -> Result<Self, String> {
        let words: Vec<&str> = line.split_whitespace().collect();
        let mut spoken = Self::default();
        let mut rest = Vec::new();
        let mut at = 0;
        let mut date_end = None;
        while let Some(tail) = words.get(at..)
            && let Some(word) = tail.first()
        {
            if let Some((date, taken)) = date_phrase(tail, today, at == 0)? {
                if spoken.date.replace(date).is_some() {
                    return Err(format!("“{}” is a second date", phrase(tail, taken)));
                }
                at += taken;
                date_end = Some(at);
            } else if let Some((time, anchor, taken)) =
                time_phrase(tail, at == 0 || date_end == Some(at))?
            {
                if spoken.time.replace(time).is_some() {
                    return Err(format!("“{}” is a second time", phrase(tail, taken)));
                }
                spoken.anchor = anchor;
                at += taken;
            } else {
                rest.push(*word);
                at += 1;
            }
        }
        spoken.rest = rest.join(" ");
        Ok(spoken)
    }

    /// Writes the line that `parse` reads back to this value, as `Bern tomorrow around 11`, so
    /// that an app shows the field after a change of the date. The words are English. A rest
    /// that starts with a clock word goes after the time. A rest that starts with a date, as
    /// `so Bern`, goes after the date and the time.
    // shortcut: a rest that ends in `arrive` or `day after` loses those words in a round trip,
    // and so does a rest that ends in `am` or `on` before a numeric date. A rest that starts
    // with an hour (`10 Downing Street`) next to a date without a time reads back as a time.
    // Change the written form if a real place name does so.
    #[must_use]
    pub fn text(&self, today: Date) -> String {
        let date = self.date.map(|date| date_text(date, today));
        let time = self.time.map(|time| {
            let word = match self.anchor {
                Anchor::At => "at",
                Anchor::Around => "around",
                Anchor::By => "by",
            };
            match time.minute() {
                0 => format!("{word} {}", time.hour()),
                minute => format!("{word} {}:{minute:02}", time.hour()),
            }
        });
        let rest = Some(self.rest.clone());
        // A rest such as `10 Downing Street` reads as a time at the start of the line, so it
        // goes after the time.
        let rest_words: Vec<&str> = self.rest.split_whitespace().collect();
        let reads_as_time = time.is_some() && !matches!(time_phrase(&rest_words, true), Ok(None));
        // A weekday of two letters (`so`, `do`) is a date at the start of the line only.
        let reads_as_date = (date.is_some() || time.is_some())
            && matches!(date_phrase(&rest_words, today, true), Ok(Some(_)));
        let parts = if reads_as_time || reads_as_date {
            [date, time, rest]
        } else {
            [rest, date, time]
        };
        parts
            .into_iter()
            .flatten()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Joins the first `taken` words for an error text.
fn phrase(words: &[&str], taken: usize) -> String {
    words.get(..taken).unwrap_or(words).join(" ")
}

/// Reads the date phrase at the start of `words` and gives the date and the number of words.
/// `at_start` is true when `words` start the line.
fn date_phrase(
    words: &[&str],
    today: Date,
    at_start: bool,
) -> Result<Option<(Date, usize)>, String> {
    let Some(first) = words.first() else {
        return Ok(None);
    };
    if let Some((days, taken)) = relative_days(words) {
        let date = today
            .checked_add(jiff::Span::new().days(days))
            .map_err(|error| format!("“{}” is out of range: {error}", phrase(words, taken)))?;
        return Ok(Some((date, taken)));
    }
    if let Some((weekday, taken)) = weekday_phrase(words, at_start) {
        // `Fr. 18.12.`: a calendar date after the weekday is the date, and the weekday must fit.
        if let Some(tail) = words.get(taken..)
            && let Some((date, more)) = calendar_phrase(tail, today)?
        {
            let taken = taken + more;
            if date.weekday() != weekday {
                return Err(format!("“{}” names another weekday", phrase(words, taken)));
            }
            return Ok(Some((date, taken)));
        }
        // `next` on the same weekday means the day one week later. A plain weekday means today.
        let date = if today.weekday() == weekday && !same_word(first, "next") {
            Ok(today)
        } else {
            today.nth_weekday(1, weekday)
        };
        let date =
            date.map_err(|error| format!("“{}” is out of range: {error}", phrase(words, taken)))?;
        return Ok(Some((date, taken)));
    }
    if let Some(found) = calendar_phrase(words, today)? {
        return Ok(Some(found));
    }
    // `am 18.5.` or `on 18 May`: the lead word goes with the date. A relative day keeps its
    // lead, so that `am Morgen` stays text.
    if (same_word(first, "am") || same_word(first, "on"))
        && let Some(tail) = words.get(1..)
        && let Some((date, taken)) = calendar_phrase(tail, today)?
    {
        return Ok(Some((date, taken + 1)));
    }
    Ok(None)
}

/// Reads `18.5.`, `18 May`, `May 18` or `18 May 2028` at the start of `words` and gives the date
/// and the number of words.
fn calendar_phrase(words: &[&str], today: Date) -> Result<Option<(Date, usize)>, String> {
    let Some(first) = words.first() else {
        return Ok(None);
    };
    if let Some(date) = numeric_date(first, today)? {
        return Ok(Some((date, 1)));
    }
    let Some(second) = words.get(1) else {
        return Ok(None);
    };
    let day_month = short_number(first)
        .zip(month_number(second))
        .or_else(|| short_number(second).zip(month_number(first)));
    let Some((day, month)) = day_month else {
        return Ok(None);
    };
    let year = words
        .get(2)
        .filter(|word| digits(word, 4..=4))
        .and_then(|word| word.parse().ok());
    let taken = 2 + usize::from(year.is_some());
    calendar_date(&phrase(words, taken), day, month, year, today).map(|date| Some((date, taken)))
}

/// Reads `18.5.`, `18.5.2026` or `2026-05-18`. A word of another shape is no date.
fn numeric_date(word: &str, today: Date) -> Result<Option<Date>, String> {
    let dotted: Vec<&str> = word.split('.').collect();
    let dashed: Vec<&str> = word.split('-').collect();
    let (day, month, year) = match (dotted.as_slice(), dashed.as_slice()) {
        ([day, month, ""], _) => (*day, *month, None),
        ([day, month, year], _) | (_, [year, month, day]) => (*day, *month, Some(*year)),
        _ => return Ok(None),
    };
    if !digits(day, 1..=2) || !digits(month, 1..=2) || year.is_some_and(|year| !digits(year, 4..=4))
    {
        return Ok(None);
    }
    // The digit counts above keep each number in its type.
    let (Ok(day), Ok(month)) = (day.parse(), month.parse()) else {
        return Ok(None);
    };
    let year = year.and_then(|year| year.parse().ok());
    calendar_date(word, day, month, year, today).map(Some)
}

/// Builds the date. Without a year, the date is the first on or after `today`.
fn calendar_date(
    text: &str,
    day: i8,
    month: i8,
    year: Option<i16>,
    today: Date,
) -> Result<Date, String> {
    let date = match year {
        Some(year) => Date::new(year, month, day).ok(),
        // Eight years reach the next 29 Feb, also across 2100, which has none.
        None => (0..=8)
            .filter_map(|ahead| today.year().checked_add(ahead))
            .filter_map(|year| Date::new(year, month, day).ok())
            .find(|date| *date >= today),
    };
    date.ok_or_else(|| format!("“{text}” is not a valid date"))
}

/// Reads the time phrase at the start of `words`: an optional anchor, the clock word, an
/// optional `Uhr` and an optional `am` or `pm`. `bare` lets a bare hour be a time. A separate
/// `am` counts only at the end of the line, so that `3 am Bahnhof` stays German.
fn time_phrase(words: &[&str], bare: bool) -> Result<Option<(Time, Anchor, usize)>, String> {
    let (mut anchor, mut taken) = anchor_lead(words);
    let mut lead = taken > 0;
    let Some(mut clock) = words.get(taken).copied() else {
        return Ok(None);
    };
    if !lead && let Some(after) = clock.strip_prefix('~') {
        (anchor, lead, clock) = (Anchor::Around, true, after);
    }
    let Some(word) = ClockWord::parse(clock) else {
        return Ok(None);
    };
    taken += 1;
    let hour_word = words.get(taken).is_some_and(|word| is_hour_word(word));
    taken += usize::from(hour_word);
    let spoken = words
        .get(taken)
        .and_then(|word| Meridiem::parse(word))
        .filter(|meridiem| matches!(meridiem, Meridiem::Pm) || taken + 1 == words.len())
        .filter(|_| !hour_word && word.meridiem.is_none() && (1..=12).contains(&word.hour));
    // A separate `pm` marks the hour as well as `3pm` does: `Bern 3 pm` is a time.
    let marked = clock.contains(':') || hour_word || word.meridiem.is_some() || spoken.is_some();
    if !(lead || bare || marked) {
        return Ok(None);
    }
    taken += usize::from(spoken.is_some());
    match word.time(spoken) {
        Some(time) => Ok(Some((time, anchor, taken))),
        // A bare number that is no hour stays text, as in `42 Wall Street`.
        None if !(lead || marked) => Ok(None),
        None => Err(format!("“{clock}” is not a valid time")),
    }
}

/// Writes a date as `parse` reads it back: `today`, `tomorrow`, `on monday` within the week,
/// `18.5.` within the year ahead, else `18.5.2026`.
fn date_text(date: Date, today: Date) -> String {
    let days = (date - today).get_days();
    match days {
        0 => "today".to_owned(),
        1 => "tomorrow".to_owned(),
        2..=6 => WEEKDAYS
            .iter()
            .find(|(weekday, _)| *weekday == date.weekday())
            .and_then(|(_, names)| names.first())
            .map_or_else(String::new, |name| format!("on {name}")),
        _ if days > 0 && calendar_date("", date.day(), date.month(), None, today) == Ok(date) => {
            format!("{}.{}.", date.day(), date.month())
        }
        _ => format!("{}.{}.{}", date.day(), date.month(), date.year()),
    }
}

#[cfg(test)]
mod tests;
