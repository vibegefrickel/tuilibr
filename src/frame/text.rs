//! Text that fits a number of terminal cells: the measure, the cut with `…`, a row with a left
//! and a right side, and the short text of a byte count.

use ratatui::text::{Line, Span};

/// Cut `text` to at most `max` terminal cells (not chars: emoji and CJK take two). Mark a cut
/// with `…`. The measure is per grapheme, as the terminal draws it: ❤️ is one heart, two cells.
pub fn truncate_width(text: &str, max: usize) -> String {
    use unicode_segmentation::UnicodeSegmentation as _;
    if display_width(text) <= max {
        return text.to_owned();
    }
    let Some(room) = max.checked_sub(1) else {
        return String::new();
    };
    let mut used = 0;
    let mut cut: String = text
        .graphemes(true)
        .take_while(|grapheme| {
            used += display_width(grapheme);
            used <= room
        })
        .collect();
    cut.truncate(cut.trim_end().len());
    cut.push('…');
    cut
}

/// Cut `text` to at most `max` terminal cells from its start, so the end stays: `…long query`
/// for an input that grows at its end. The measure is per grapheme, as in `truncate_width`.
pub(super) fn truncate_start(text: &str, max: usize) -> String {
    use unicode_segmentation::UnicodeSegmentation as _;
    if display_width(text) <= max {
        return text.to_owned();
    }
    let Some(room) = max.checked_sub(1) else {
        return String::new();
    };
    let mut used = 0;
    let mut tail: Vec<&str> = text
        .graphemes(true)
        .rev()
        .take_while(|grapheme| {
            used += display_width(grapheme);
            used <= room
        })
        .collect();
    tail.reverse();
    let mut cut = String::from('…');
    cut.push_str(tail.concat().trim_start());
    cut
}

/// The terminal cells that `text` occupies, per grapheme, with the width rule of ratatui.
///
/// ratatui adds one cell for each halfwidth katakana sound mark. A grapheme with a control
/// character, as a tab or a line break, takes no cell: ratatui drops it.
pub fn display_width(text: &str) -> usize {
    use ratatui::buffer::CellWidth as _;
    use unicode_segmentation::UnicodeSegmentation as _;
    text.graphemes(true)
        .filter(|grapheme| !grapheme.contains(char::is_control))
        .map(|grapheme| usize::from(grapheme.cell_width()))
        .sum()
}

/// `left` at the start and `right` at the end of a row of `width`, at least one column apart.
/// The left text gives way first, from its end, so the pill, the details and the icons stay.
pub fn spread(left: Vec<Span<'static>>, right: Vec<Span<'static>>, width: usize) -> Line<'static> {
    let right_width = spans_width(&right);
    if right_width == 0 {
        return Line::from(cut(left, width));
    }
    if right_width >= width {
        return Line::from(cut(right, width));
    }
    let mut spans = cut(left, width - right_width - 1);
    let gap = width - right_width - spans_width(&spans);
    spans.push(Span::raw(" ".repeat(gap)));
    spans.extend(right);
    Line::from(spans)
}

/// `text` cut to `max` columns with `…`, at the start when `keep_end`, else at the end.
pub(super) fn truncate(text: &str, max: usize, keep_end: bool) -> String {
    if keep_end {
        truncate_start(text, max)
    } else {
        truncate_width(text, max)
    }
}

/// The spans that fit `room`. The first span that does not fit gets a cut with `…`, and the rest
/// drop.
pub(super) fn cut(spans: Vec<Span<'static>>, room: usize) -> Vec<Span<'static>> {
    let mut room = room;
    let mut kept = Vec::new();
    for span in spans {
        let width = display_width(&span.content);
        if width <= room {
            room -= width;
            kept.push(span);
            continue;
        }
        if room > 0 {
            kept.push(Span::styled(
                truncate_width(&span.content, room),
                span.style,
            ));
        }
        break;
    }
    kept
}

/// The columns that `spans` take.
pub fn spans_width(spans: &[Span<'_>]) -> usize {
    spans.iter().map(|span| display_width(&span.content)).sum()
}

/// A byte count as a short text for a detail row: `512 B`, `2.0 KB`, `5.0 MB`. A unit is 1024 of
/// the unit before it, and TB is the largest unit.
pub fn byte_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    // 1023.95 and more rounds to `1024.0` in the text, so it takes the next unit.
    while value >= 1023.95 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    match UNITS.get(unit) {
        Some(name) if unit > 0 => format!("{value:.1} {name}"),
        _ => format!("{bytes} B"),
    }
}
