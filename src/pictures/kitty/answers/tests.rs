use super::{ANSWER_WAIT, AnswerKeys, AnswerReader, MAX_ANSWER_BYTES};
use crate::pictures::test_support::key_events;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use std::time::Instant;

const MISSING: &[u8] = b"\x1b_Gi=4000000001,p=1;ENOENT: image not found\x1b\\";

/// One read of `bytes`: the key bytes.
fn read_once(bytes: &[u8]) -> Vec<u8> {
    let mut reader = AnswerReader::default();
    let mut keys = Vec::new();
    reader.read(bytes, &mut keys);
    assert_eq!(reader.pending(), 0);
    keys
}

#[test]
fn a_whole_answer_goes_without_a_trace() {
    assert!(read_once(MISSING).is_empty());
    assert_eq!(read_once(b"j\x1b_Gi=4000000002;OK\x1b\\k"), b"jk");
    assert!(read_once(b"\x1b_GENOENT: no id;x\x1b\\").is_empty());
}

#[test]
fn key_bytes_pass_untouched() {
    let input = b"jk\x1b[A\x1b[<0;3;4M+\x1bx\x1b_Xother apc\x1b\\-";
    assert_eq!(read_once(input), input);
}

#[test]
fn keys_around_answers_keep_their_order() {
    let mut input = b"a".to_vec();
    input.extend_from_slice(MISSING);
    input.extend_from_slice(b"\x1b[B");
    input.extend_from_slice(b"\x1b_Gi=9,p=2;ENOENT: image not found\x1b\\");
    input.push(b'z');
    assert_eq!(read_once(&input), b"a\x1b[Bz");
}

#[test]
fn an_answer_in_pieces_waits_for_its_end() {
    // A lone `ESC` at the end of a read is the Escape key, as crossterm reads it, so the first
    // piece has two bytes at least.
    for split in 2..MISSING.len() {
        let mut reader = AnswerReader::default();
        let mut keys = Vec::new();
        let mut first = b"j".to_vec();
        first.extend_from_slice(&MISSING[..split]);
        reader.read(&first, &mut keys);
        let mut second = MISSING[split..].to_vec();
        second.push(b'k');
        reader.read(&second, &mut keys);
        assert_eq!(keys, b"jk", "{split}");
        assert_eq!(reader.pending(), 0);
    }
}

#[test]
fn an_unterminated_answer_gives_the_keys_back() {
    let mut reader = AnswerReader::default();
    let mut keys = Vec::new();
    let mut start = b"\x1b_Gi=1;".to_vec();
    start.resize(MAX_ANSWER_BYTES, b'x');
    reader.read(&start, &mut keys);
    assert!(keys.is_empty(), "the start waits");
    assert_eq!(reader.pending(), MAX_ANSWER_BYTES);

    reader.read(b"jk", &mut keys);
    assert_eq!(reader.pending(), 0);
    let mut expected = start.clone();
    expected.extend_from_slice(b"jk");
    assert_eq!(keys, expected, "every byte comes back as a key");

    // The reader works again after the cap.
    keys.clear();
    reader.read(MISSING, &mut keys);
    assert!(keys.is_empty());
    assert_eq!(reader.pending(), 0);
}

#[test]
fn release_gives_the_waiting_bytes_back() {
    let mut reader = AnswerReader::default();
    let mut keys = Vec::new();
    reader.read(b"\x1b_Gi=1", &mut keys);
    reader.release(&mut keys);
    assert_eq!(keys, b"\x1b_Gi=1");
    assert_eq!(reader.pending(), 0);
}

/// Every event through `keys` at `now`: the events for the app.
fn read_events_at(keys: &mut AnswerKeys, events: Vec<Event>, now: Instant) -> Vec<Event> {
    events
        .into_iter()
        .flat_map(|event| keys.read(event, now))
        .collect()
}

/// Every event through `keys`, all at one time.
fn read_events(keys: &mut AnswerKeys, events: Vec<Event>) -> Vec<Event> {
    read_events_at(keys, events, Instant::now())
}

#[test]
fn key_events_of_an_answer_go_without_a_trace() {
    let mut reader = AnswerKeys::default();
    let mut input = key_events(b"j");
    input.extend(key_events(MISSING));
    input.extend(key_events(b"k"));
    let events = read_events(&mut reader, input);
    assert_eq!(events, key_events(b"jk"));
    assert_eq!(reader.wait(Instant::now()), None);
    let ok = key_events(b"\x1b_Gi=4000000002;OK\x1b\\");
    assert!(read_events(&mut reader, ok).is_empty());
}

#[test]
fn a_broken_answer_goes_and_other_keys_come_back_in_order() {
    let mut reader = AnswerKeys::default();
    // Alt+`_` and `G` start an answer, and the arrow ends it: the keys of the answer go.
    let mut input = key_events(b"\x1b_Gi=1;q");
    let arrow = Event::Key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    input.push(arrow.clone());
    // Alt+`_` without `G` is no answer: it comes back with its next key.
    input.extend(key_events(b"+\x1b_x"));
    let events = read_events(&mut reader, input);
    let mut expected = vec![arrow];
    expected.extend(key_events(b"+\x1b_x"));
    assert_eq!(events, expected);
}

#[test]
fn a_resize_or_a_focus_event_inside_an_answer_keeps_the_hold() {
    for between in [Event::Resize(80, 24), Event::FocusGained, Event::FocusLost] {
        let mut reader = AnswerKeys::default();
        let (head, tail) = MISSING.split_at(12);
        let mut input = key_events(head);
        input.push(between.clone());
        input.extend(key_events(tail));
        input.extend(key_events(b"k"));
        let events = read_events(&mut reader, input);
        let mut expected = vec![between.clone()];
        expected.extend(key_events(b"k"));
        assert_eq!(
            events, expected,
            "{between:?}: the event goes alone, at once"
        );
        assert_eq!(reader.wait(Instant::now()), None);
    }
}

#[test]
fn a_quiet_input_ends_the_hold() {
    let start = Instant::now();
    let mut reader = AnswerKeys::default();
    let events = read_events_at(&mut reader, key_events(b"\x1b_Gi=1;jk"), start);
    assert!(events.is_empty());
    assert_eq!(reader.wait(start), Some(ANSWER_WAIT));
    let early = start + ANSWER_WAIT / 2;
    assert!(reader.release_stale(early).is_empty());
    assert_eq!(reader.wait(early), Some(ANSWER_WAIT / 2), "still held");

    let late = start + ANSWER_WAIT;
    assert!(
        reader.release_stale(late).is_empty(),
        "the keys of a broken answer go"
    );
    assert_eq!(reader.wait(late), None);
    let events = read_events_at(&mut reader, key_events(b"j"), late);
    assert_eq!(events, key_events(b"j"));
}

#[test]
fn a_quiet_input_gives_a_lone_alt_underscore_back() {
    let start = Instant::now();
    let mut reader = AnswerKeys::default();
    let events = read_events_at(&mut reader, key_events(b"\x1b_"), start);
    assert!(events.is_empty());
    assert_eq!(
        reader.release_stale(start + ANSWER_WAIT),
        key_events(b"\x1b_")
    );
}

#[test]
fn the_hold_starts_at_its_first_event() {
    let start = Instant::now();
    let mut reader = AnswerKeys::default();
    read_events_at(&mut reader, key_events(b"\x1b_G"), start);
    read_events_at(&mut reader, key_events(b"i=1"), start + ANSWER_WAIT / 2);
    assert_eq!(reader.wait(start + ANSWER_WAIT / 2), Some(ANSWER_WAIT / 2));
    // A new hold after a whole answer starts again.
    let later = start + 2 * ANSWER_WAIT;
    read_events_at(&mut reader, key_events(b";OK\x1b\\\x1b_G"), later);
    assert_eq!(reader.wait(later), Some(ANSWER_WAIT));
}

#[test]
fn an_unterminated_answer_drops_its_key_events() {
    let mut reader = AnswerKeys::default();
    let mut bytes = b"\x1b_Gi=1;".to_vec();
    bytes.resize(MAX_ANSWER_BYTES + 1, b'x');
    bytes.push(b'j');
    let events = read_events(&mut reader, key_events(&bytes));
    assert_eq!(events, key_events(b"j"), "only the key after the cap comes");
}
