//! The keyword tables and the clock shape of the spoken parser.

use jiff::civil::Weekday;

use super::Anchor;
use crate::time::clock_word::digits;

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

/// The words after a clock word that make it a time, as in `11 Uhr` or `11 o'clock`.
const HOUR_WORDS: [&str; 4] = ["uhr", "o'clock", "o’clock", "oclock"];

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

/// Tells if `word` is `Uhr` or `o'clock`, so that the clock word before it is a time.
pub(super) fn is_hour_word(word: &str) -> bool {
    is_word_of(word, &HOUR_WORDS)
}

/// Tells if `words` starts with the lowercase `phrase`.
fn starts_with(words: &[&str], phrase: &[&str]) -> bool {
    words.len() >= phrase.len()
        && phrase
            .iter()
            .zip(words)
            .all(|(keyword, word)| same_word(word, keyword))
}

/// The day words after `in` and a count, as in `in 3 days` or `in 3 Tagen`.
const DAY_UNITS: [&str; 4] = ["day", "days", "tag", "tagen"];

/// Gives the distance in days and the number of words of a relative date word. `in N days`
/// counts from 1 to 30 days, so that `in 45 days` stays text.
pub(super) fn relative_days(words: &[&str]) -> Option<(i64, usize)> {
    if starts_with(words, &["day", "after", "tomorrow"]) {
        return Some((2, 3));
    }
    if let [lead, count, unit, ..] = words
        && same_word(lead, "in")
        && is_word_of(unit, &DAY_UNITS)
        && digits(count, 1..=2)
        && let Ok(days @ 1..=30) = count.parse::<i64>()
    {
        return Some((days, 3));
    }
    let first = words.first()?;
    DAYS.iter()
        .find(|(name, _)| same_word(first, name))
        .map(|(_, days)| (*days, 1))
}

/// Gives the weekday and the number of words of a weekday with an optional lead. A name can end
/// in a dot or a comma (`Freitag, 4.12.`). A name of two letters counts only at the start of the
/// line, after a lead or with a dot, because `so` and `do` are also words of a sentence:
/// `Bern so gegen 11`.
pub(super) fn weekday_phrase(words: &[&str], at_start: bool) -> Option<(Weekday, usize)> {
    let lead = usize::from(
        words
            .first()
            .is_some_and(|word| is_word_of(word, &WEEKDAY_LEADS)),
    );
    let word = words.get(lead)?;
    let word = word.strip_suffix(',').unwrap_or(word);
    let undotted = word.strip_suffix('.');
    let short_counts = at_start || lead == 1 || undotted.is_some();
    let name = undotted.unwrap_or(word);
    WEEKDAYS
        .iter()
        .find(|(_, names)| {
            names
                .iter()
                .any(|known| same_word(name, known) && (known.len() > 2 || short_counts))
        })
        .map(|(weekday, _)| (*weekday, lead + 1))
}

/// Gives the number of a month name, from 1.
pub(super) fn month_number(word: &str) -> Option<i8> {
    let index = MONTHS.iter().position(|names| is_word_of(word, names))?;
    i8::try_from(index + 1).ok()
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
