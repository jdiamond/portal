//! How much room text takes on screen, and what fits in less. Text is measured
//! and cut a grapheme at a time, as Ratatui draws it.

use ratatui::buffer::CellWidth;
use ratatui::text::{Line, Span};
use unicode_segmentation::UnicodeSegmentation;

/// The pieces a text is drawn as. Control characters aren't drawn.
pub(crate) fn graphemes(text: &str) -> impl DoubleEndedIterator<Item = &str> {
    text.graphemes(true)
        .filter(|grapheme| !grapheme.contains(char::is_control))
}

/// How many cells a text takes.
pub(crate) fn cells(text: &str) -> usize {
    graphemes(text)
        .map(|grapheme| usize::from(grapheme.cell_width()))
        .sum()
}

/// The first of these that fit in `room` cells.
pub(crate) fn fitting<'a>(
    graphemes: impl Iterator<Item = &'a str>,
    mut room: usize,
) -> Vec<&'a str> {
    graphemes
        .map_while(|grapheme| {
            room = room.checked_sub(grapheme.cell_width().into())?;
            Some(grapheme)
        })
        .collect()
}

/// A text within `max` cells, with `…` for the end it loses to fit.
pub(crate) fn truncate(text: &str, max: usize) -> String {
    truncate_line(Line::from(text), max).to_string()
}

/// The same for a line of several styles.
pub(crate) fn truncate_line(line: Line, max: usize) -> Line {
    let whole = |span: &Span| cells(&span.content);
    if line.spans.iter().map(whole).sum::<usize>() <= max {
        return line;
    }
    let Some(mut room) = max.checked_sub(1) else {
        return Line::default();
    };
    let mut spans = Vec::new();
    for span in line.spans {
        let left = room.checked_sub(whole(&span));
        if let Some(left) = left {
            room = left;
            spans.push(span);
            continue;
        }
        let kept = fitting(graphemes(&span.content), room).concat();
        spans.push(Span::styled(kept + "…", span.style));
        break;
    }
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::{Color, Style};

    #[test]
    fn a_text_is_cut_between_graphemes_to_make_room_for_the_ellipsis() {
        assert_eq!(cells("e\u{301}\t漢"), 3, "as drawn");
        assert_eq!(truncate("plain", 5), "plain");
        assert_eq!(truncate("plain", 4), "pla…");
        assert_eq!(truncate("plain", 1), "…");
        assert_eq!(truncate("plain", 0), "");
        assert_eq!(truncate("漢字", 3), "漢…");
        assert_eq!(truncate("漢字", 2), "…");
        // An accent stays with its letter.
        assert_eq!(truncate("e\u{301}tude", 2), "e\u{301}…");
    }

    #[test]
    fn a_line_is_cut_in_the_style_of_what_is_cut() {
        let red = Style::default().fg(Color::Red);
        let line = Line::from(vec![Span::raw("one "), Span::styled("two", red)]);
        assert_eq!(truncate_line(line.clone(), 7), line);

        let cut = truncate_line(line.clone(), 6);
        assert_eq!(cut.to_string(), "one t…");
        assert_eq!(cut.spans[1].style, red);
        assert_eq!(truncate_line(line, 4).to_string(), "one…");
    }
}
