//! The spoken parser: the table of the request, the date words, the anchors, the errors and the
//! text that `parse` reads back.

use jiff::civil::{Date, Time, date, time};

use super::{Anchor, Spoken};

/// Sunday, 29 Nov 2026.
fn today() -> Date {
    date(2026, 11, 29)
}

fn parse(line: &str) -> Spoken {
    Spoken::parse(line, today()).unwrap_or_else(|error| panic!("{line}: {error}"))
}

fn error(line: &str) -> String {
    Spoken::parse(line, today()).expect_err(line)
}

fn spoken(rest: &str, date: Option<Date>, time: Option<Time>, anchor: Anchor) -> Spoken {
    Spoken {
        date,
        time,
        anchor,
        rest: rest.to_owned(),
    }
}

fn at(hours: i8, minutes: i8) -> Time {
    time(hours, minutes, 0, 0)
}

#[test]
fn reads_the_table_of_the_request() {
    let tomorrow = Some(date(2026, 11, 30));
    let rows = [
        (
            "Bern tomorrow around 11",
            spoken("Bern", tomorrow, Some(at(11, 0)), Anchor::Around),
        ),
        ("Bern", spoken("Bern", None, None, Anchor::At)),
        (
            "tomorrow 7:30 Leipzig Hbf",
            spoken("Leipzig Hbf", tomorrow, Some(at(7, 30)), Anchor::At),
        ),
        (
            "Zell am See saturday by 18",
            spoken(
                "Zell am See",
                Some(date(2026, 12, 5)),
                Some(at(18, 0)),
                Anchor::By,
            ),
        ),
        ("Raum 3", spoken("Raum 3", None, None, Anchor::At)),
        (
            "Bern 18.5. um 9",
            spoken("Bern", Some(date(2027, 5, 18)), Some(at(9, 0)), Anchor::At),
        ),
        ("Morgenrot", spoken("Morgenrot", None, None, Anchor::At)),
    ];
    for (line, want) in rows {
        assert_eq!(parse(line), want, "{line}");
    }
}

#[test]
fn reads_each_date_word() {
    let rows = [
        ("today", date(2026, 11, 29)),
        ("Heute", date(2026, 11, 29)),
        ("tomorrow", date(2026, 11, 30)),
        ("morgen", date(2026, 11, 30)),
        ("day after tomorrow", date(2026, 12, 1)),
        ("Übermorgen", date(2026, 12, 1)),
        ("yesterday", date(2026, 11, 28)),
        ("gestern", date(2026, 11, 28)),
        ("in 1 day", date(2026, 11, 30)),
        ("In 2 Days", date(2026, 12, 1)),
        ("in 30 days", date(2026, 12, 29)),
        ("in 3 Tagen", date(2026, 12, 2)),
        ("in 1 Tag", date(2026, 11, 30)),
        ("sunday", date(2026, 11, 29)),
        ("monday", date(2026, 11, 30)),
        ("next mon", date(2026, 11, 30)),
        ("next sunday", date(2026, 12, 6)),
        ("Next So", date(2026, 12, 6)),
        ("on sunday", date(2026, 11, 29)),
        ("on Tuesday", date(2026, 12, 1)),
        ("am Mittwoch", date(2026, 12, 2)),
        ("do", date(2026, 12, 3)),
        ("freitag", date(2026, 12, 4)),
        ("sa", date(2026, 12, 5)),
        ("18.5.", date(2027, 5, 18)),
        ("29.11.", date(2026, 11, 29)),
        ("18.5.2026", date(2026, 5, 18)),
        ("2026-05-18", date(2026, 5, 18)),
        ("may 18", date(2027, 5, 18)),
        ("18 may", date(2027, 5, 18)),
        ("24. Dezember", date(2026, 12, 24)),
        ("29.2.", date(2028, 2, 29)),
        ("Fr. 4.12.", date(2026, 12, 4)),
        ("Freitag, 4.12.", date(2026, 12, 4)),
        ("Fri 4 Dec", date(2026, 12, 4)),
        ("next friday 4.12.", date(2026, 12, 4)),
    ];
    for (line, want) in rows {
        assert_eq!(
            parse(line),
            spoken("", Some(want), None, Anchor::At),
            "{line}"
        );
    }
}

#[test]
fn reads_each_time_shape() {
    let rows = [
        ("11", Some(at(11, 0))),
        ("11:30", Some(at(11, 30))),
        ("Bern 11 Uhr", Some(at(11, 0))),
        ("Bern 11 o'clock", Some(at(11, 0))),
        ("Bern 11 O’Clock", Some(at(11, 0))),
        ("Bern 11 OCLOCK", Some(at(11, 0))),
        ("Bern um 11", Some(at(11, 0))),
        ("Bern at 11", Some(at(11, 0))),
        ("Bern 11am", Some(at(11, 0))),
        ("Bern 12am", Some(at(0, 0))),
        ("1 pm", Some(at(13, 0))),
        ("1 pm Bern", Some(at(13, 0))),
        ("tomorrow at 9 pm please", Some(at(21, 0))),
        ("Bern tomorrow 1 pm", Some(at(13, 0))),
        ("Bern 3 pm", Some(at(15, 0))),
        ("Bern 3 pm Zürich", Some(at(15, 0))),
        ("Bern 12 am", Some(at(0, 0))),
        ("Fr. 4.12. 9 Uhr", Some(at(9, 0))),
        ("Bern 0:15", Some(at(0, 15))),
    ];
    for (line, want) in rows {
        assert_eq!(parse(line).time, want, "{line}");
    }
}

#[test]
fn takes_a_lead_word_and_a_year_with_the_date() {
    let rows = [
        (
            "Bern am 18.5. um 9",
            "Bern",
            date(2027, 5, 18),
            Some(at(9, 0)),
        ),
        ("Bern on 18 May", "Bern", date(2027, 5, 18), None),
        ("Bern 18 May 2028", "Bern", date(2028, 5, 18), None),
        (
            "Bern May 18 2028 at 9",
            "Bern",
            date(2028, 5, 18),
            Some(at(9, 0)),
        ),
        (
            "Bern am 24. Dezember 2026",
            "Bern",
            date(2026, 12, 24),
            None,
        ),
    ];
    for (line, rest, want, time) in rows {
        assert_eq!(
            parse(line),
            spoken(rest, Some(want), time, Anchor::At),
            "{line}"
        );
    }
    // A relative day keeps its lead word: `am Morgen` means "in the morning".
    assert_eq!(parse("Bern am Morgen").rest, "Bern am");
    assert!(error("Bern 31 June 2028").contains("“31 June 2028”"));
}

#[test]
fn keeps_words_that_only_look_like_a_time() {
    assert_eq!(
        parse("3 am Bahnhof"),
        spoken("am Bahnhof", None, Some(at(3, 0)), Anchor::At)
    );
    assert_eq!(
        parse("Bus 7 nach Bern"),
        spoken("Bus 7 nach Bern", None, None, Anchor::At)
    );
    assert_eq!(
        parse("Bern by bus"),
        spoken("Bern by bus", None, None, Anchor::At)
    );
    assert_eq!(parse("Frankfurt an der Oder").rest, "Frankfurt an der Oder");
    assert_eq!(
        parse("42 Wall Street"),
        spoken("42 Wall Street", None, None, Anchor::At)
    );
    assert_eq!(
        parse("tomorrow 30 min"),
        spoken("30 min", Some(date(2026, 11, 30)), None, Anchor::At)
    );
    assert_eq!(
        parse("Bern tomorrow 11"),
        spoken(
            "Bern",
            Some(date(2026, 11, 30)),
            Some(at(11, 0)),
            Anchor::At
        )
    );
}

#[test]
fn a_two_letter_weekday_in_a_sentence_needs_a_lead_or_a_dot() {
    let sunday = date(2026, 11, 29);
    let thursday = date(2026, 12, 3);
    let eleven = Some(at(11, 0));
    assert_eq!(
        parse("Bern so gegen 11"),
        spoken("Bern so", None, eleven, Anchor::Around),
        "`so` is a word of the sentence"
    );
    assert_eq!(
        parse("Bern am So gegen 11"),
        spoken("Bern", Some(sunday), eleven, Anchor::Around)
    );
    assert_eq!(
        parse("Bern Do. 11"),
        spoken("Bern", Some(thursday), eleven, Anchor::At)
    );
    assert_eq!(parse("So 11"), spoken("", Some(sunday), eleven, Anchor::At));
}

#[test]
fn reads_each_anchor() {
    let rows = [
        ("Bern around 11", Anchor::Around),
        ("Bern about 11", Anchor::Around),
        ("Bern gegen 11", Anchor::Around),
        ("Bern ca. 11", Anchor::Around),
        ("Bern ~ 11", Anchor::Around),
        ("Bern ~11", Anchor::Around),
        ("Bern by 11", Anchor::By),
        ("Bern arrive 11", Anchor::By),
        ("Bern arrive by 11", Anchor::By),
        ("Bern bis 11", Anchor::By),
        ("Bern an 11", Anchor::By),
        ("Bern at 11", Anchor::At),
        ("Bern um 11", Anchor::At),
        ("Bern from 11", Anchor::At),
        ("Bern ab 11", Anchor::At),
        ("Bern 11:00", Anchor::At),
    ];
    for (line, anchor) in rows {
        assert_eq!(
            parse(line),
            spoken("Bern", None, Some(at(11, 0)), anchor),
            "{line}"
        );
    }
}

#[test]
fn names_the_bad_text_in_each_error() {
    assert!(error("Bern 31.2.").contains("“31.2.”"));
    assert!(error("Bern 2026-02-30").contains("“2026-02-30”"));
    assert!(error("Bern 30 feb").contains("“30 feb”"));
    assert!(error("Bern 25:00").contains("“25:00”"));
    assert!(error("Bern um 24").contains("“24”"));
    assert!(error("Bern 13pm").contains("“13pm”"));
    assert!(error("today tomorrow").contains("“tomorrow”"));
    assert!(error("um 9 um 10").contains("“um 10”"));
    assert!(error("Sa 4.12.").contains("“Sa 4.12.” names another weekday"));
}

#[test]
fn writes_a_text_that_parses_back() {
    let rows = [
        (
            spoken(
                "Bern",
                Some(date(2026, 11, 30)),
                Some(at(11, 0)),
                Anchor::Around,
            ),
            "Bern tomorrow around 11",
        ),
        (
            spoken(
                "Bern",
                Some(date(2026, 11, 29)),
                Some(at(7, 30)),
                Anchor::At,
            ),
            "Bern today at 7:30",
        ),
        (
            spoken(
                "Zell am",
                Some(date(2026, 12, 5)),
                Some(at(18, 0)),
                Anchor::By,
            ),
            "Zell am on saturday by 18",
        ),
        (
            spoken("Bern", Some(date(2026, 12, 10)), None, Anchor::At),
            "Bern 10.12.",
        ),
        (
            spoken("Bern", Some(date(2027, 11, 28)), None, Anchor::At),
            "Bern 28.11.",
        ),
        (
            spoken("Bern", Some(date(2027, 11, 29)), None, Anchor::At),
            "Bern 29.11.2027",
        ),
        (
            spoken("Bern", Some(date(2026, 11, 28)), None, Anchor::At),
            "Bern 28.11.2026",
        ),
        (
            spoken("Zell an", None, Some(at(9, 0)), Anchor::At),
            "Zell an at 9",
        ),
        (
            spoken(
                "so Bern",
                Some(date(2026, 11, 30)),
                Some(at(11, 0)),
                Anchor::Around,
            ),
            "tomorrow around 11 so Bern",
        ),
        (
            spoken("do laundry", Some(date(2026, 11, 30)), None, Anchor::At),
            "tomorrow do laundry",
        ),
        (spoken("", None, None, Anchor::At), ""),
    ];
    for (value, want) in rows {
        assert_eq!(value.text(today()), want);
        assert_eq!(parse(want), value, "{want}");
    }
}

#[test]
fn takes_o_clock_after_an_hour_as_uhr() {
    assert_eq!(
        parse("Bern 11 o'clock"),
        spoken("Bern", None, Some(at(11, 0)), Anchor::At)
    );
    assert_eq!(
        parse("next tue around 13 oclock Hopfgarten"),
        spoken(
            "Hopfgarten",
            Some(date(2026, 12, 1)),
            Some(at(13, 0)),
            Anchor::Around
        )
    );
}

#[test]
fn in_days_counts_from_1_to_30_and_keeps_other_counts_as_text() {
    assert_eq!(
        parse("Bern in 2 days at 9"),
        spoken("Bern", Some(date(2026, 12, 1)), Some(at(9, 0)), Anchor::At)
    );
    for line in [
        "in 0 days",
        "in 31 days",
        "in 045 days",
        "in +5 days",
        "in two days",
    ] {
        assert_eq!(parse(line).date, None, "{line}");
    }
    assert_eq!(parse("in 3 days").text(today()), "on wednesday");
}

#[test]
fn text_of_a_rest_that_starts_with_a_number_parses_back() {
    for line in [
        "at 9 10 Downing Street",
        "tomorrow around 9:30 10 Downing Street",
    ] {
        let value = parse(line);
        assert_eq!(parse(&value.text(today())), value, "{line}");
    }
    assert_eq!(parse("at 9 Bern").text(today()), "Bern at 9");
}

/// Each order of a place, a date phrase and a time phrase gives the three parts, and its text reads
/// back to the same value. A bare hour is not in the list: in the middle of a line it stays text.
#[test]
fn realistic_lines_parse_and_read_back() {
    let places = [
        "Zell am See",
        "Raum 3",
        "Bus 7 nach Bern",
        "42 Wall Street",
        "Café am Markt",
    ];
    let dates = [
        ("", None),
        ("tomorrow", Some(date(2026, 11, 30))),
        ("morgen", Some(date(2026, 11, 30))),
        ("on friday", Some(date(2026, 12, 4))),
        ("am Freitag", Some(date(2026, 12, 4))),
        ("Fr.", Some(date(2026, 12, 4))),
        ("next mo", Some(date(2026, 11, 30))),
        ("18.5.", Some(date(2027, 5, 18))),
        ("am 18.5.", Some(date(2027, 5, 18))),
        ("18 May", Some(date(2027, 5, 18))),
        ("on 18 May", Some(date(2027, 5, 18))),
        ("18 May 2028", Some(date(2028, 5, 18))),
        ("29.2.", Some(date(2028, 2, 29))),
        ("in 3 days", Some(date(2026, 12, 2))),
        ("in 3 Tagen", Some(date(2026, 12, 2))),
        ("Übermorgen", Some(date(2026, 12, 1))),
        ("day after tomorrow", Some(date(2026, 12, 1))),
        ("Fr. 4.12.", Some(date(2026, 12, 4))),
        ("Freitag, 4.12.", Some(date(2026, 12, 4))),
        ("2026-12-04", Some(date(2026, 12, 4))),
    ];
    let times = [
        ("", None, Anchor::At),
        ("at 9", Some(at(9, 0)), Anchor::At),
        ("um 9", Some(at(9, 0)), Anchor::At),
        ("9 Uhr", Some(at(9, 0)), Anchor::At),
        ("um 9 Uhr", Some(at(9, 0)), Anchor::At),
        ("9:30", Some(at(9, 30)), Anchor::At),
        ("around 9", Some(at(9, 0)), Anchor::Around),
        ("~9", Some(at(9, 0)), Anchor::Around),
        ("by 18", Some(at(18, 0)), Anchor::By),
        ("3pm", Some(at(15, 0)), Anchor::At),
        ("3 pm", Some(at(15, 0)), Anchor::At),
        ("15:00", Some(at(15, 0)), Anchor::At),
        ("gegen 9", Some(at(9, 0)), Anchor::Around),
        ("bis 18 Uhr", Some(at(18, 0)), Anchor::By),
    ];
    let mut bad = Vec::new();
    let mut count = 0;
    for place in places {
        for (date_text, want_date) in dates {
            for (time_text, want_time, anchor) in times {
                let orders = [
                    [place, date_text, time_text],
                    [place, time_text, date_text],
                    [date_text, time_text, place],
                    [time_text, date_text, place],
                    [date_text, place, time_text],
                    [time_text, place, date_text],
                ];
                for order in orders {
                    let line = order
                        .iter()
                        .filter(|p| !p.is_empty())
                        .copied()
                        .collect::<Vec<_>>()
                        .join(" ");
                    count += 1;
                    let want = spoken(place, want_date, want_time, anchor);
                    match Spoken::parse(&line, today()) {
                        Ok(value) if value == want => {
                            let text = value.text(today());
                            match Spoken::parse(&text, today()) {
                                Ok(back) if back == value => {}
                                back => bad.push(format!("TRIP {line:?} -> {text:?} -> {back:?}")),
                            }
                        }
                        got => bad.push(format!("PARSE {line:?} -> {got:?}")),
                    }
                }
            }
        }
    }
    assert!(count > 8_000, "{count} lines");
    assert!(
        bad.is_empty(),
        "{} of {count} lines:\n{}",
        bad.len(),
        bad.join("\n")
    );
}
