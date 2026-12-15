//! The answers of the terminal that come after the start queries. crossterm reads a late answer
//! as key presses, so the reader of the keys drops it here, before the keys act.
//!
//! `AnswerKeys` removes each whole Kitty answer `ESC _ G ... ESC \` first, early or late. So an
//! Alt+`_` that reaches this filter is a user key. A late OSC 10 answer `ESC ] 10;rgb:... BEL`
//! arrives as Alt+`]`, `1`, `0`, ... and Ctrl+`g` (or Alt+`\` for an ST end). A late OSC 4 answer
//! of the palette `ESC ] 4;n;rgb:... BEL` and a late OSC 11 answer of the background arrive in the
//! same way. The owed OSC answer covers the OSC 4 and OSC 11 answers too, but only the OSC 10
//! answer pays for it. A terminal that answers DA1 but never OSC 10 keeps one owed OSC 10 answer
//! until `OWED_FOR` ends. Until then, a real Alt+`]` and the printable keys after it go, until
//! Alt+`\`, Ctrl+`g`, a key that fits no answer or the key after `MAX_ANSWER_KEYS` ends the
//! swallow.

use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};

use crate::pictures::kitty::{answers::AnswerKeys, query::LateAnswers};

/// The result of one read: the events for the keys, in their order.
#[derive(Debug, Default)]
pub struct Filtered {
    /// The events that belong to no answer. A held event comes back with a later read.
    pub events: Vec<Event>,
}

/// The time in which a late answer of the start queries can still come.
///
/// After it, nothing is owed. Else a terminal that never answers OSC 10 eats Alt+`]` and the keys
/// after it for the whole run. A late answer comes well inside this time.
pub(crate) const OWED_FOR: Duration = Duration::from_secs(5);

/// The most printable keys of one OSC answer. The longest one, an OSC 4 answer with 16 bits per
/// channel (`4;255;rgb:ffff/ffff/ffff`), has 24 keys. A longer run is typed text.
const MAX_ANSWER_KEYS: usize = 32;

/// The filter of the terminal events.
///
/// Every event passes it once, in its order. `AnswerKeys` reads the Kitty answers first and holds
/// the keys that can start one for at most `ANSWER_WAIT`. Then the owed late answers of the start
/// go, for at most `OWED_FOR` after the start.
#[derive(Debug)]
pub struct LateAnswerFilter {
    keys: AnswerKeys,
    /// The owed answers. An OSC answer ends with Alt+`\` or Ctrl+`g`.
    owed: LateAnswers,
    /// An OSC answer is in progress.
    inside: bool,
    /// The first two keys after the opener of an OSC answer in progress: `10` for OSC 10, `11`
    /// for OSC 11, `4;` for OSC 4.
    osc_head: [Option<char>; 2],
    /// The printable keys of the OSC answer in progress.
    answer_keys: usize,
    /// After this time nothing is owed, unless an answer is in progress.
    owed_until: Instant,
}

/// A filter that owes nothing: every key of the user passes.
impl Default for LateAnswerFilter {
    fn default() -> Self {
        Self::new(LateAnswers::default())
    }
}

impl LateAnswerFilter {
    /// A filter for the `owed` late answers of the start queries, which can come within
    /// `OWED_FOR` from now.
    pub fn new(owed: LateAnswers) -> Self {
        Self::owed_from(owed, Instant::now())
    }

    /// `new` with the start at `start`, for a test that pins the time.
    pub(crate) fn owed_from(owed: LateAnswers, start: Instant) -> Self {
        Self {
            keys: AnswerKeys::default(),
            owed,
            inside: false,
            osc_head: [None; 2],
            answer_keys: 0,
            owed_until: start + OWED_FOR,
        }
    }

    /// Reads one event at `now`. A whole Kitty answer never pays for the OSC 10 answer.
    pub fn read(&mut self, event: Event, now: Instant) -> Filtered {
        self.expire(now);
        let events = self.keys.read(event, now);
        Filtered {
            events: self.pass(events),
        }
    }

    /// Gives the held events back when they waited `ANSWER_WAIT` at `now` and no answer ended.
    pub fn release_stale(&mut self, now: Instant) -> Filtered {
        self.expire(now);
        let events = self.keys.release_stale(now);
        Filtered {
            events: self.pass(events),
        }
    }

    /// Gives every held event back now, before a picker takes the terminal.
    pub fn release(&mut self) -> Filtered {
        let events = self.keys.release();
        Filtered {
            events: self.pass(events),
        }
    }

    /// The time until the held events come back, or `None` without a held event. The loop of
    /// the app waits no longer than this for its next event.
    pub fn wait(&self, now: Instant) -> Option<Duration> {
        self.keys.wait(now)
    }

    /// The answers that are still owed.
    #[cfg(test)]
    pub(crate) const fn owed(&self) -> LateAnswers {
        self.owed
    }

    /// Nothing is owed after `OWED_FOR`, unless an answer is in progress.
    fn expire(&mut self, now: Instant) {
        if now >= self.owed_until && !self.inside {
            self.owed = LateAnswers::default();
        }
    }

    /// The `events` that are no part of an owed late answer.
    fn pass(&mut self, events: Vec<Event>) -> Vec<Event> {
        events
            .into_iter()
            .filter(|event| !self.swallows(event))
            .collect()
    }

    /// True when `event` belongs to an owed late answer. A resize, a focus report or a key
    /// release passes and keeps the swallow, because crossterm can put it between the keys of
    /// one answer. A press that fits no answer ends the swallow. Only Alt+`]` opens a swallow:
    /// `AnswerKeys` already removed each whole Kitty answer, so an Alt+`_` here is a user key.
    fn swallows(&mut self, event: &Event) -> bool {
        let Event::Key(key) = event else {
            return false;
        };
        if key.kind != KeyEventKind::Press {
            return false;
        }
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Char(']') if alt && !self.inside && self.owed.foreground => {
                self.inside = true;
                true
            }
            KeyCode::Char('\\') if alt && self.inside => self.end_answer(),
            KeyCode::Char('g') if ctrl && self.inside => self.end_answer(),
            KeyCode::Char(character)
                if self.inside
                    && self.answer_keys < MAX_ANSWER_KEYS
                    && !alt
                    && !ctrl
                    && character.is_ascii()
                    && !character.is_ascii_control() =>
            {
                self.answer_keys += 1;
                if let Some(free) = self.osc_head.iter_mut().find(|key| key.is_none()) {
                    *free = Some(character);
                }
                true
            }
            _ => {
                self.inside = false;
                self.osc_head = [None; 2];
                self.answer_keys = 0;
                false
            }
        }
    }

    /// The last key of an OSC answer. Only the OSC 10 answer pays for the owed OSC answer: the
    /// OSC 4 answers and the OSC 11 answer come before it.
    fn end_answer(&mut self) -> bool {
        self.inside = false;
        self.answer_keys = 0;
        if std::mem::take(&mut self.osc_head) == [Some('1'), Some('0')] {
            self.owed.foreground = false;
        }
        true
    }
}
