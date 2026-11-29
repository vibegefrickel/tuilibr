//! The keyword tables and the clock shape of the spoken parser.

use std::ops::RangeInclusive;

use jiff::civil::{Time, Weekday};

use super::Anchor;

/// The one-word dates and their distance from today in days.
const DAYS: [(&str, i64); 7] = [
    ("today", 0),
    ("heute", 0),
    ("tomorrow", 1),
    ("morgen", 1),
    ("übermorgen", 2),
    ("yesterday", -1),
    ("gestern", -1),
];

/// The weekdays and their names. The first name is the English name that `text` writes.
pub(super) const WEEKDAYS: [(Weekday, &[&str]); 7] = [
    (Weekday::Monday, &["monday", "mon", "montag", "mo"]),
    (Weekday::Tuesday, &["tuesday", "tue", "dienstag", "di"]),
    (Weekday::Wednesday, &["wednesday", "wed", "mittwoch", "mi"]),
    (Weekday::Thursday, &["thursday", "thu", "donnerstag", "do"]),
    (Weekday::Friday, &["friday", "fri", "freitag", "fr"]),
    (Weekday::Saturday, &["saturday", "sat", "samstag", "sa"]),
    (Weekday::Sunday, &["sunday", "sun", "sonntag", "so"]),
];

/// The words before a weekday. They count only before a weekday, so `Zell am See` stays text.
const WEEKDAY_LEADS: [&str; 3] = ["next", "on", "am"];

/// The month names in English and German, in the order of the months.
const MONTHS: [&[&str]; 12] = [
    &["january", "jan", "januar", "jän"],
    &["february", "feb", "februar"],
    &["march", "mar", "märz", "mär"],
    &["april", "apr"],
    &["may", "mai"],
    &["june", "jun", "juni"],
    &["july", "jul", "juli"],
    &["august", "aug"],
    &["september", "sep", "sept"],
    &["october", "oct", "oktober", "okt"],
    &["november", "nov"],
    &["december", "dec", "dezember", "dez"],
];

/// The anchor words before a time. The longer phrase comes first, so `arrive by` wins.
const ANCHORS: [(&[&str], Anchor); 14] = [
    (&["arrive", "by"], Anchor::By),
    (&["arrive"], Anchor::By),
    (&["by"], Anchor::By),
    (&["bis"], Anchor::By),
    (&["an"], Anchor::By),
    (&["around"], Anchor::Around),
    (&["about"], Anchor::Around),
    (&["gegen"], Anchor::Around),
    (&["ca."], Anchor::Around),
    (&["~"], Anchor::Around),
    (&["at"], Anchor::At),
    (&["um"], Anchor::At),
    (&["from"], Anchor::At),
    (&["ab"], Anchor::At),
];

/// Tells if `word` is `keyword` without case. The keyword is lowercase. The comparison is per
/// character, so that `ÜBERMORGEN` matches `übermorgen`.
pub(super) fn same_word(word: &str, keyword: &str) -> bool {
    word.chars()
        .flat_map(char::to_lowercase)
        .eq(keyword.chars())
}

/// Tells if `word` is one of the lowercase keywords.
fn is_word_of(word: &str, keywords: &[&str]) -> bool {
    keywords.iter().any(|keyword| same_word(word, keyword))
}

/// Tells if `words` starts with the lowercase `phrase`.
fn starts_with(words: &[&str], phrase: &[&str]) -> bool {
    words.len() >= phrase.len()
        && phrase
            .iter()
            .zip(words)
            .all(|(keyword, word)| same_word(word, keyword))
}

/// Gives the distance in days and the number of words of a relative date word.
pub(super) fn relative_days(words: &[&str]) -> Option<(i64, usize)> {
    if starts_with(words, &["day", "after", "tomorrow"]) {
        return Some((2, 3));
    }
    let first = words.first()?;
    DAYS.iter()
        .find(|(name, _)| same_word(first, name))
        .map(|(_, days)| (*days, 1))
}

/// Gives the weekday and the number of words of a weekday with an optional lead.
pub(super) fn weekday_phrase(words: &[&str]) -> Option<(Weekday, usize)> {
    let lead = usize::from(
        words
            .first()
            .is_some_and(|word| is_word_of(word, &WEEKDAY_LEADS)),
    );
    let word = words.get(lead)?;
    WEEKDAYS
        .iter()
        .find(|(_, names)| is_word_of(word, names))
        .map(|(weekday, _)| (*weekday, lead + 1))
}

/// Gives the number of a month name, from 1.
pub(super) fn month_number(word: &str) -> Option<i8> {
    let index = MONTHS.iter().position(|names| is_word_of(word, names))?;
    i8::try_from(index + 1).ok()
}

/// Tells if `part` has only ASCII digits and a length in `sizes`, so that a number fits its type.
pub(super) fn digits(part: &str, sizes: RangeInclusive<usize>) -> bool {
    sizes.contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_digit())
}

/// Reads a day of one or two digits with an optional dot, as in `18` or `18.`.
pub(super) fn short_number(word: &str) -> Option<i8> {
    let number = word.strip_suffix('.').unwrap_or(word);
    digits(number, 1..=2).then(|| number.parse().ok()).flatten()
}

/// Gives the anchor and the number of its words at the start of `words`, or `At` and 0.
pub(super) fn anchor_lead(words: &[&str]) -> (Anchor, usize) {
    ANCHORS
        .iter()
        .find(|(phrase, _)| starts_with(words, phrase))
        .map_or((Anchor::At, 0), |(phrase, anchor)| (*anchor, phrase.len()))
}

/// The half of the day after a 12-hour time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Meridiem {
    /// `am`: the hours before noon.
    Am,
    /// `pm`: the hours from noon.
    Pm,
}

impl Meridiem {
    /// Reads `am` or `pm` without case.
    pub(super) const fn parse(word: &str) -> Option<Self> {
        if word.eq_ignore_ascii_case("am") {
            Some(Self::Am)
        } else if word.eq_ignore_ascii_case("pm") {
            Some(Self::Pm)
        } else {
            None
        }
    }

    /// Gives the 24-hour value of a 12-hour time. `12am` is 0 and `12pm` is 12.
    pub(super) const fn twenty_four_hours(self, hours: u32) -> Option<u32> {
        if hours == 0 || hours > 12 {
            return None;
        }
        Some(hours % 12 + if matches!(self, Self::Pm) { 12 } else { 0 })
    }
}

/// Reads the hours, the minutes and the attached `am` or `pm` of `H`, `HH`, `H:MM` or `HH:MM`.
/// The values can be out of range.
pub(super) fn clock_shape(text: &str) -> Option<(u32, u32, Option<Meridiem>)> {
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
    let (hours, minutes) = body.split_once(':').unwrap_or((body, "00"));
    if !digits(hours, 1..=2) || !digits(minutes, 2..=2) {
        return None;
    }
    Some((hours.parse().ok()?, minutes.parse().ok()?, meridiem))
}

/// Gives the time of the hours and the minutes, or `None` out of range, so that `25:00` is no
/// time.
pub(super) fn clock_time(hours: u32, minutes: u32) -> Option<Time> {
    let hours = i8::try_from(hours).ok()?;
    let minutes = i8::try_from(minutes).ok()?;
    Time::new(hours, minutes, 0, 0).ok()
}
