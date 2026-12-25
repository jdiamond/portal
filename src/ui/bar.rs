//! The title and status bars, each built from pieces that one function fits to
//! the line.

use ratatui::Frame;
use ratatui::buffer::CellWidth;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Span;

use crate::app::App;
use crate::config::Border;

/// What can be on a bar, declared from the highest priority to the lowest, which
/// is the reverse of the order they give way in. A prompt being typed in is
/// ahead of them all.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Slot {
    /// The warning that leaving drops queued actions.
    Leaving,
    /// What answers a key, for a moment.
    Notice,
    /// That a new list dropped selected rows.
    LostRows,
    Errors,
    Filter,
    Search,
    /// Loading, operations in progress, or done.
    Activity,
    Sorting,
    Title,
    Sort,
    /// Which of the rows shown the cursor is on, and how many there are.
    Position,
    Hints,
}

/// What is on a bar's left and on its right, in the order shown. Where a piece
/// is says nothing about its priority.
struct Bar {
    left: &'static [Slot],
    right: &'static [Slot],
}

const TITLE_BAR: Bar = Bar {
    left: &[Slot::Title],
    right: &[Slot::Sort],
};

const STATUS_BAR: Bar = Bar {
    left: &[
        Slot::Filter,
        Slot::Search,
        Slot::Leaving,
        Slot::Notice,
        Slot::LostRows,
        Slot::Activity,
        Slot::Sorting,
        Slot::Hints,
    ],
    right: &[Slot::Errors, Slot::Position],
};

/// The fewest cells between two pieces, which is what a separator takes.
const GAP: usize = 3;
const SEPARATOR: &str = " │ ";
/// The cells an open prompt has, label and all, before lower priorities get any.
const PROMPT_WIDTH: usize = 22;
/// The cells a long filter, search, or title keeps before lower priorities get
/// any.
const USEFUL: usize = 20;
/// The most cells of an error's message to show.
const ERROR_MESSAGE: usize = 40;
/// The fewest cells of a message worth showing beside the `…`.
const WORTH: usize = 8;

/// The end of a text that is cut away, leaving `…` in its place.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Cut {
    Start,
    End,
}

/// One way of writing a piece: text that can be cut, between text that stays.
#[derive(Clone, Debug, PartialEq)]
struct Form {
    head: String,
    give: String,
    tail: String,
    cut: Cut,
    /// The fewest cells of `give` worth showing beside the `…`.
    keep: usize,
}

impl Form {
    /// Text shown whole or not at all.
    fn whole(text: impl Into<String>) -> Self {
        Self {
            head: text.into(),
            give: String::new(),
            tail: String::new(),
            cut: Cut::End,
            keep: 0,
        }
    }

    /// Text that loses its end as room runs out, after a label that stays.
    fn cut(head: impl Into<String>, give: impl Into<String>) -> Self {
        Self {
            head: head.into(),
            give: give.into(),
            tail: String::new(),
            cut: Cut::End,
            keep: 1,
        }
    }

    /// A sentence, which says nothing once only a scrap of it is left.
    fn message(text: impl Into<String>) -> Self {
        Self {
            keep: WORTH,
            ..Self::cut("", text)
        }
    }

    fn full(&self) -> String {
        format!("{}{}{}", self.head, self.give, self.tail)
    }

    /// The text within `width` cells, if it can be written that narrow.
    fn within(&self, width: usize) -> Option<String> {
        let full = self.full();
        let wide = cells(&full);
        if wide <= width {
            // Text that shows nothing takes no place, nor a gap beside one.
            return (wide > 0).then_some(full);
        }
        let room = width.checked_sub(cells(&self.head) + cells(&self.tail) + 1)?;
        if room < self.keep {
            return None;
        }
        let give = Span::raw(self.give.as_str());
        let mut graphemes: Vec<&str> = give
            .styled_graphemes(Style::default())
            .map(|grapheme| grapheme.symbol)
            .collect();
        if self.cut == Cut::Start {
            graphemes.reverse();
        }
        let mut left = room;
        let mut kept: Vec<&str> = graphemes
            .into_iter()
            .take_while(|grapheme| {
                let fits = usize::from(grapheme.cell_width()) <= left;
                left = left.saturating_sub(grapheme.cell_width().into());
                fits
            })
            .collect();
        if self.cut == Cut::Start {
            kept.reverse();
        }
        let kept = kept.concat();
        let kept = match self.cut {
            Cut::Start => kept.as_str(),
            Cut::End => kept.trim_end(),
        };
        if self.keep > 0 && kept.is_empty() {
            return None;
        }
        Some(match self.cut {
            Cut::Start => format!("{}…{kept}{}", self.head, self.tail),
            Cut::End => format!("{}{kept}…{}", self.head, self.tail),
        })
    }
}

/// That a filter leaves no rows, with the filter cut short to fit in `width`.
pub(crate) fn nothing_matches(filter: &str, width: usize) -> String {
    let form = Form {
        tail: "\"".into(),
        ..Form::cut("Nothing matches \"", filter)
    };
    form.within(width).unwrap_or_else(|| form.full())
}

/// How many cells a text takes as it is drawn.
fn cells(text: &str) -> usize {
    Span::raw(text)
        .styled_graphemes(Style::default())
        .map(|grapheme| usize::from(grapheme.symbol.cell_width()))
        .sum()
}

#[derive(Clone, Debug, PartialEq)]
enum Shape {
    /// The ways to write it, the preferred one first.
    Text(Vec<Form>),
    /// An open prompt, with this label. It is as wide as what is left.
    Prompt(String),
}

/// One thing a bar says.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Piece {
    slot: Slot,
    /// The cells it claims before any lower priority gets some. Past them it
    /// only gets what is left once those have claimed theirs.
    holds: usize,
    shape: Shape,
}

impl Piece {
    fn text(slot: Slot, holds: usize, forms: Vec<Form>) -> Self {
        Self {
            slot,
            holds,
            shape: Shape::Text(forms),
        }
    }

    fn prompt(slot: Slot, label: impl Into<String>) -> Self {
        Self {
            slot,
            holds: PROMPT_WIDTH,
            shape: Shape::Prompt(label.into()),
        }
    }

    fn is_prompt(&self) -> bool {
        matches!(self.shape, Shape::Prompt(_))
    }

    /// Its width and text within `limit` cells, if it can be that narrow. A
    /// prompt takes any width, and its text is drawn by its input.
    fn within(&self, limit: usize) -> Option<(usize, String)> {
        match &self.shape {
            Shape::Prompt(_) => (limit > 0).then(|| (limit, String::new())),
            Shape::Text(forms) => forms
                .iter()
                .find_map(|form| form.within(limit))
                .map(|text| (cells(&text), text)),
        }
    }
}

/// A piece that has room, and where on the line it goes.
struct Placed<'a> {
    piece: &'a Piece,
    /// Whether it follows another on its side of the bar.
    follows: bool,
    x: usize,
    width: usize,
    text: String,
}

/// Fit pieces to a line `width` cells wide, at least [`GAP`] cells apart, the
/// left ones from its start and the right ones to its end. Those that don't fit
/// are left out, the lowest priorities first.
fn fit<'a>(left: &'a [Piece], right: &'a [Piece], width: usize) -> Vec<Placed<'a>> {
    let pieces: Vec<&Piece> = left.iter().chain(right).collect();
    let mut order: Vec<usize> = (0..pieces.len()).collect();
    order.sort_by_key(|&i| (!pieces[i].is_prompt(), pieces[i].slot));

    let mut shown: Vec<Option<(usize, String)>> = vec![None; pieces.len()];
    let mut used = 0;
    // First each claims what it holds out for, then they grow into the rest.
    for claiming in [true, false] {
        for &i in &order {
            let piece = pieces[i];
            // A prompt grows last, into what nothing else wants.
            if !claiming && piece.is_prompt() {
                continue;
            }
            let (mine, apart) = match &shown[i] {
                Some((mine, _)) => (*mine, 0),
                None => (0, if used == 0 { 0 } else { GAP }),
            };
            let free = (width - used).saturating_sub(apart) + mine;
            let limit = if claiming {
                piece.holds.min(free)
            } else {
                free
            };
            if let Some((wide, text)) = piece.within(limit) {
                used = used + apart + wide - mine;
                shown[i] = Some((wide, text));
            }
        }
    }
    if let Some(&first) = order.first()
        && pieces[first].is_prompt()
        && let Some((wide, _)) = &mut shown[first]
    {
        *wide += width - used;
    }

    let right_width = shown[left.len()..]
        .iter()
        .flatten()
        .map(|(wide, _)| wide + GAP)
        .sum::<usize>()
        .saturating_sub(GAP);
    let mut placed = Vec::new();
    let mut shown = shown.into_iter();
    for (side, start) in [(left, 0), (right, width - right_width)] {
        let mut x = start;
        for (piece, shown) in side.iter().zip(shown.by_ref()) {
            let Some((wide, text)) = shown else {
                continue;
            };
            placed.push(Placed {
                piece,
                follows: x > start,
                x,
                width: wide,
                text,
            });
            x += wide + GAP;
        }
    }
    placed
}

/// A piece's words, if it has something to say.
fn piece(app: &App, slot: Slot) -> Option<Piece> {
    // All it wants, ahead of any lower priority.
    let all = |forms| Piece::text(slot, usize::MAX, forms);
    Some(match slot {
        Slot::Leaving => {
            let queued = app.leave_warning()?;
            let actions = if queued == 1 { "action" } else { "actions" };
            all(vec![
                Form::whole(format!(
                    "{queued} queued {actions} would be dropped. Press again to leave"
                )),
                // Whole at 40 columns, for up to 999.
                Form::message(format!("Press again to leave and drop {queued} queued")),
            ])
        }
        Slot::Notice => all(vec![Form::message(app.live_notice()?)]),
        Slot::LostRows => {
            let count = app.lost_selected()?;
            let rows = if count == 1 { "row" } else { "rows" };
            all(vec![
                Form::whole(format!("{count} selected {rows} no longer listed")),
                Form::message(format!("{count} selected gone")),
            ])
        }
        Slot::Errors => errors(app)?,
        Slot::Filter if app.filtering => Piece::prompt(slot, "Filter: "),
        Slot::Filter => {
            let filter = Some(app.filter_text()).filter(|text| !text.is_empty())?;
            Piece::text(slot, USEFUL, vec![Form::cut("Filter: ", filter)])
        }
        Slot::Search => {
            let label = format!("Search {}: ", app.search_direction.arrow());
            if app.searching {
                Piece::prompt(slot, label)
            } else {
                let query = Some(app.search_text()).filter(|text| !text.is_empty())?;
                Piece::text(slot, USEFUL, vec![Form::cut(label, query)])
            }
        }
        Slot::Activity => all(vec![Form::message(app.activity()?)]),
        Slot::Sorting => all(vec![Form::message(app.sorting()?)]),
        Slot::Title => {
            let forms = title(app, app.filtered_indices().len());
            // The last form is the counts alone, which are never cut to make room
            // for what is below.
            let counts = forms.last().map_or(0, |form| cells(&form.full()));
            Piece::text(slot, USEFUL.max(counts), forms)
        }
        Slot::Sort => all(vec![Form::cut("sort: ", app.view.sort_label()?)]),
        Slot::Position => {
            let row = app.current_row()? + 1;
            let shown = app.filtered_indices().len();
            let place = crate::ui::place(row, shown);
            all(vec![Form::whole(format!("{place}{}", more(app)))])
        }
        Slot::Hints => {
            // At a prompt the keys are text.
            if app.filtering || app.searching {
                return None;
            }
            let hints: Vec<String> = app
                .hints()
                .iter()
                .map(|(key, what)| format!("{key} {what}"))
                .collect();
            // Fewer of them as room runs out, and only the room left over.
            let forms = (1..=hints.len())
                .rev()
                .map(|count| Form::whole(hints[..count].join(" · ")))
                .collect();
            Piece::text(slot, 0, forms)
        }
    })
}

/// The last error, how many there are, and how to see them. At a prompt, only
/// how many.
fn errors(app: &App) -> Option<Piece> {
    let (name, message) = app.errors.back()?;
    let count = app.errors.len();
    let bare = Form::whole(format!("⚠ {count}"));
    // There the keys are text, and a message would crowd what is being typed.
    if app.filtering || app.searching {
        return Some(Piece::text(Slot::Errors, usize::MAX, vec![bare]));
    }
    // One line: what follows a newline would be cut off, hint and all.
    let line = message.lines().map(str::trim).find(|line| !line.is_empty());
    let line = Form::cut("", line.unwrap_or_default())
        .within(ERROR_MESSAGE)
        .unwrap_or_default();
    let how = app
        .show_errors_key()
        .map(|key| format!(" · {key} to show"))
        .unwrap_or_default();
    let said = |tail: String| Form {
        head: format!("⚠ {name}: "),
        tail,
        ..Form::message(line.as_str())
    };
    let short = format!("⚠ {count}{how}");
    Some(Piece::text(
        Slot::Errors,
        cells(&short),
        vec![
            said(format!(" ({count} total){how}")),
            // What it says comes before how many there are.
            said(how.clone()),
            // Without room for the message, which item it was.
            Form {
                head: "⚠ ".into(),
                tail: how.clone(),
                ..Form::message(name.as_str())
            },
            Form::whole(short),
            bare,
        ],
    ))
}

/// `+` after a count of rows for as long as there may be more to come.
fn more(app: &App) -> &'static str {
    if app.view.whole { "" } else { "+" }
}

/// What the view is called, what it was opened with, and how many items it shows
/// and has selected. What it was opened with gives way first, from its start,
/// since the end of a path says the most, then the label, and the counts stay.
fn title(app: &App, shown: usize) -> Vec<Form> {
    let total = app.view.items.len();
    // Where the list command filters, there's nothing to count but what it
    // listed.
    let filter_var = app.view.filter_var();
    let mut count = if filter_var.is_some() || !app.filtering && app.filter_text().is_empty() {
        total.to_string()
    } else {
        format!("{shown} / {total}")
    };
    count.push_str(more(app));
    if app.view.outdated() {
        count.push_str(" outdated");
    }
    let selected = app.view.marked.len();
    if selected > 0 {
        count.push_str(&format!(" · {selected} selected"));
        let hidden = app.hidden_selected();
        if hidden > 0 {
            count.push_str(&format!(", {hidden} hidden"));
        }
    }
    // What it was opened with says which one this is. The filter is left out:
    // it shows along the bottom, and may have changed since.
    let args: Vec<&str> = app
        .view
        .args
        .iter()
        .filter(|(var, _)| Some(var.as_str()) != filter_var)
        .map(|(_, arg)| arg.as_str())
        .collect();

    let label = app.view.label.as_str();
    let tail = format!(" · {count}");
    let named = Form {
        tail: tail.clone(),
        ..Form::cut("", label)
    };
    let mut forms = Vec::new();
    if !args.is_empty() {
        forms.push(Form {
            tail,
            cut: Cut::Start,
            keep: 0,
            ..Form::cut(format!("{label}: "), args.join(", "))
        });
    }
    forms.push(named);
    // With no room for any of the label, the counts stand alone.
    forms.push(Form {
        keep: 0,
        ..Form::cut("", count)
    });
    forms
}

/// The pieces of one side of a bar that have something to say.
fn pieces(app: &App, slots: &[Slot]) -> Vec<Piece> {
    slots.iter().filter_map(|&slot| piece(app, slot)).collect()
}

/// Everything both bars have to say, for telling when that changes.
pub(crate) fn contents(app: &App) -> Vec<Piece> {
    [TITLE_BAR, STATUS_BAR]
        .iter()
        .flat_map(|bar| pieces(app, &[bar.left, bar.right].concat()))
        .collect()
}

/// Draw the title bar along the top of `area`, the table's, over its frame.
pub(crate) fn draw_title(frame: &mut Frame, area: Rect, app: &App) {
    draw_title_bar(frame, area, app, &TITLE_BAR);
}

fn draw_title_bar(frame: &mut Frame, area: Rect, app: &App, bar: &Bar) {
    let (left, right) = (pieces(app, bar.left), pieces(app, bar.right));
    // A box has corners, and a space between each and the text. Without one the
    // text starts at the edge, like the cells under it.
    let corner = u16::from(matches!(app.border(), Border::Full | Border::Rounded));
    let inside = Rect {
        x: area.x + corner,
        width: area.width.saturating_sub(2 * corner),
        height: area.height.min(1),
        ..area
    };
    let line = Rect {
        x: inside.x + corner,
        width: inside.width.saturating_sub(2 * corner),
        ..inside
    };
    if line.is_empty() {
        return;
    }
    for placed in fit(&left, &right, line.width.into()) {
        // A space on each side keeps the text off the rule it sits on.
        let style = app.theme().style(class(placed.piece.slot));
        let start = line.x + placed.x as u16;
        let end = start + placed.width as u16;
        let buffer = frame.buffer_mut();
        if start > inside.x {
            buffer.set_stringn(start - 1, line.y, " ", 1, style);
        }
        if end < inside.right() {
            buffer.set_stringn(end, line.y, " ", 1, style);
        }
        draw_piece(frame, line, app, &placed);
    }
}

/// Draw the status bar, which is always there.
pub(crate) fn draw_status(frame: &mut Frame, area: Rect, app: &App) {
    if area.is_empty() {
        return;
    }
    let (left, right) = (pieces(app, STATUS_BAR.left), pieces(app, STATUS_BAR.right));
    // With nothing but quiet pieces, the whole line is quiet.
    let quiet = left.iter().chain(&right).all(|p| class(p.slot) == "muted");
    let class = if quiet { "muted" } else { "status" };
    frame.buffer_mut().set_style(area, app.theme().style(class));
    for placed in fit(&left, &right, area.width.into()) {
        if placed.follows {
            let x = area.x + (placed.x - GAP) as u16;
            let style = app.theme().style("status");
            frame
                .buffer_mut()
                .set_stringn(x, area.y, SEPARATOR, GAP, style);
        }
        draw_piece(frame, area, app, &placed);
    }
}

/// The theme class a piece is drawn in.
fn class(slot: Slot) -> &'static str {
    match slot {
        Slot::Title => "title",
        Slot::Sort | Slot::Position | Slot::Hints => "muted",
        _ => "status",
    }
}

/// Draw a piece in its place on `line`.
fn draw_piece(frame: &mut Frame, line: Rect, app: &App, placed: &Placed) {
    let x = line.x + placed.x as u16;
    let style = app.theme().style(class(placed.piece.slot));
    let Shape::Prompt(label) = &placed.piece.shape else {
        frame
            .buffer_mut()
            .set_stringn(x, line.y, &placed.text, placed.width, style);
        return;
    };
    // Blank all of it, so that no rule shows through what isn't typed yet.
    let labelled = format!("{label:<width$}", width = placed.width);
    frame
        .buffer_mut()
        .set_stringn(x, line.y, &labelled, placed.width, style);
    let taken = cells(label).min(placed.width);
    let input = Rect {
        x: x + taken as u16,
        width: (placed.width - taken) as u16,
        height: 1,
        ..line
    };
    if input.width > 0 {
        let textarea = match placed.piece.slot {
            Slot::Search => &app.search_textarea,
            _ => &app.filter_textarea,
        };
        frame.render_widget(textarea, input);
    }
}

/// What the status bar says besides the filter, search, position, and hints:
/// each piece's preferred words, in the order shown.
#[cfg(test)]
pub(crate) fn messages(app: &App) -> Vec<String> {
    let slots = [STATUS_BAR.left, STATUS_BAR.right].concat();
    pieces(app, &slots)
        .into_iter()
        .filter(|p| {
            !matches!(
                p.slot,
                Slot::Filter | Slot::Search | Slot::Position | Slot::Hints
            )
        })
        .filter_map(|p| p.within(usize::MAX).map(|(_, text)| text))
        .collect()
}

/// The title in full, counting `shown` rows.
#[cfg(test)]
pub(crate) fn view_title(app: &App, shown: usize) -> String {
    title(app, shown)[0].full()
}

/// The title within `width` cells.
#[cfg(test)]
pub(crate) fn view_title_within(app: &App, shown: usize, width: usize) -> String {
    let piece = Piece::text(Slot::Title, usize::MAX, title(app, shown));
    piece
        .within(width)
        .map(|(_, text)| text)
        .unwrap_or_default()
}

#[cfg(test)]
pub(crate) fn sort_title(app: &App) -> Option<String> {
    piece(app, Slot::Sort)?
        .within(usize::MAX)
        .map(|(_, text)| text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    /// A piece that is its words or a cut of them, holding out for all of them.
    fn said(slot: Slot, text: &str) -> Piece {
        Piece::text(slot, usize::MAX, vec![Form::cut("", text)])
    }

    /// What goes in each cell of a line `width` wide, with `.` where nothing does.
    fn line(left: &[Piece], right: &[Piece], width: usize) -> String {
        let mut line = vec![".".to_string(); width];
        for placed in fit(left, right, width) {
            let mut x = placed.x;
            let text = match &placed.piece.shape {
                Shape::Prompt(_) => "_".repeat(placed.width),
                Shape::Text(_) => placed.text.clone(),
            };
            for grapheme in Span::raw(text.as_str()).styled_graphemes(Style::default()) {
                line[x] = grapheme.symbol.to_string();
                for covered in 1..usize::from(grapheme.symbol.cell_width()) {
                    line[x + covered].clear();
                }
                x += usize::from(grapheme.symbol.cell_width());
            }
        }
        line.concat()
    }

    #[test]
    fn pieces_go_from_each_end_in_the_order_listed() {
        let left = [said(Slot::Hints, "one"), said(Slot::Notice, "two")];
        let right = [said(Slot::Sort, "three"), said(Slot::Errors, "four")];
        assert_eq!(line(&left, &right, 26), "one...two.....three...four");
        assert_eq!(line(&[], &right, 14), "..three...four");
        assert_eq!(line(&left, &[], 10), "one...two.");
    }

    #[test]
    fn a_fit_is_exact_and_one_cell_short_cuts_the_lowest() {
        let left = [said(Slot::Notice, "notice"), said(Slot::Activity, "busy")];
        let right = [said(Slot::Errors, "error")];
        assert_eq!(line(&left, &right, 21), "notice...busy...error");
        assert_eq!(line(&left, &right, 20), "notice...bu…...error");
        // Too narrow for any of it, it goes, and takes its gap with it.
        assert_eq!(line(&left, &right, 15), "notice....error");
        assert_eq!(line(&left, &right, 14), "notice...error");
        assert_eq!(line(&left, &right, 13), "notice...err…");
        assert_eq!(line(&left, &right, 6), "notice");
        assert_eq!(line(&left, &right, 5), "noti…");
    }

    #[test]
    fn tiny_widths_show_what_they_can_of_the_highest() {
        let left = [said(Slot::Filter, "filter"), said(Slot::Leaving, "warning")];
        assert_eq!(line(&left, &[], 0), "");
        // Not even a character beside the `…`.
        assert_eq!(line(&left, &[], 1), ".");
        assert_eq!(line(&left, &[], 2), "w…");
        let prompt = [Piece::prompt(Slot::Filter, "Filter: ")];
        assert_eq!(line(&prompt, &[], 0), "");
        assert_eq!(line(&prompt, &[], 1), "_");
        assert_eq!(fit(&[], &[], 0).len(), 0);
        for nothing in ["", "\t\n"] {
            let empty = [said(Slot::Errors, "error"), said(Slot::Activity, nothing)];
            assert_eq!(line(&empty, &[], 5), "error", "nothing takes no gap");
        }
    }

    #[test]
    fn a_wide_character_is_never_split() {
        let text = [said(Slot::Notice, "漢字漢字")];
        assert_eq!(line(&text, &[], 8), "漢字漢字");
        assert_eq!(line(&text, &[], 7), "漢字漢…");
        assert_eq!(line(&text, &[], 6), "漢字….");
        assert_eq!(line(&text, &[], 3), "漢…");
        assert_eq!(line(&text, &[], 2), "..");

        let from_start = Form {
            cut: Cut::Start,
            keep: 0,
            ..Form::cut("a: ", "漢字漢字")
        };
        assert_eq!(from_start.within(9).as_deref(), Some("a: …漢字"));
        assert_eq!(from_start.within(8).as_deref(), Some("a: …漢字"));
        assert_eq!(from_start.within(4).as_deref(), Some("a: …"));
        assert_eq!(from_start.within(3), None);
        assert_eq!(cells("e\u{301}\t漢"), 3, "as drawn");
    }

    #[test]
    fn nothing_overlaps_or_runs_past_the_line_at_any_width() {
        let pieces = [
            Piece::text(
                Slot::Filter,
                USEFUL,
                vec![Form::cut("Filter: ", "絞り込み".repeat(9))],
            ),
            Piece::prompt(Slot::Search, "Search ↓: "),
            said(Slot::Leaving, "a warning to read"),
            Piece::text(
                Slot::Errors,
                5,
                vec![Form::cut("⚠ ", "壊れた x y z"), Form::whole("⚠ 2")],
            ),
            said(Slot::Activity, "✓ Done"),
            Piece::text(Slot::Hints, 0, vec![Form::whole("q quit")]),
        ];
        for split in 0..=pieces.len() {
            let (left, right) = pieces.split_at(split);
            for width in 0..=120 {
                let mut end = 0;
                for placed in fit(left, right, width) {
                    assert!(placed.width > 0, "{width}");
                    let apart = if end == 0 { 0 } else { GAP };
                    assert!(placed.x >= end + apart, "{width} {split}");
                    end = placed.x + placed.width;
                    assert!(end <= width, "{width} {split}");
                    if let Shape::Text(_) = placed.piece.shape {
                        assert_eq!(cells(&placed.text), placed.width, "{width}");
                    }
                }
            }
        }
    }

    #[test]
    fn where_a_piece_is_has_no_say_in_its_priority() {
        let pieces = [
            said(Slot::Activity, "activity"),
            said(Slot::Errors, "errors"),
            said(Slot::Notice, "notice"),
        ];
        let shown = |left: &[Piece], right: &[Piece], width| {
            let mut shown: Vec<(Slot, String)> = fit(left, right, width)
                .into_iter()
                .map(|placed| (placed.piece.slot, placed.text))
                .collect();
            shown.sort();
            shown
        };
        for width in 0..=30 {
            let as_listed = shown(&pieces, &[], width);
            let mut turned = pieces.to_vec();
            turned.reverse();
            assert_eq!(shown(&turned, &[], width), as_listed, "{width}");
            assert_eq!(shown(&pieces[..1], &pieces[1..], width), as_listed);
        }
    }

    #[test]
    fn a_held_width_comes_before_lower_priorities_and_the_rest_after() {
        let filter = Piece::text(Slot::Filter, 9, vec![Form::cut("f: ", "a".repeat(20))]);
        let activity = Piece::text(Slot::Activity, usize::MAX, vec![Form::whole("busy")]);
        let errors = said(Slot::Errors, "error");
        let hints = Piece::text(
            Slot::Hints,
            0,
            vec![Form::whole("one two"), Form::whole("one")],
        );
        let left = [filter.clone(), activity, hints.clone()];
        // It keeps what it holds, ahead of what is below it,
        assert_eq!(line(&left, &[], 15), "f: aaaaaaaaaaa…");
        assert_eq!(line(&left, &[], 16), "f: aaaaa…...busy");
        // then takes the rest ahead of them too.
        assert_eq!(line(&left, &[], 20), "f: aaaaaaaaa…...busy");
        // It gives way to what is above it.
        let above = [filter.clone(), errors];
        assert_eq!(line(&above, &[], 16), "f: aaaa…...error");
        // Hints get only what is left, a whole one at a time.
        let below = [said(Slot::Activity, "busy"), hints];
        assert_eq!(line(&below, &[], 14), "busy...one two");
        assert_eq!(line(&below, &[], 13), "busy...one...");
        assert_eq!(line(&below, &[], 9), "busy.....");
    }

    #[test]
    fn a_position_is_whole_or_gone_and_only_the_hints_go_before_it() {
        let position = Piece::text(Slot::Position, usize::MAX, vec![Form::whole("2 of 3+")]);
        let hints = Piece::text(Slot::Hints, 0, vec![Form::whole("q quit")]);
        let right = [said(Slot::Errors, "error"), position];
        let left = [said(Slot::Activity, "loading"), hints];
        let at = |width| line(&left, &right, width);
        assert_eq!(at(40), "loading...q quit.........error...2 of 3+");
        assert_eq!(at(31), "loading.........error...2 of 3+");
        assert_eq!(at(25), "loading...error...2 of 3+");
        // What it leaves behind is free for the hints again.
        assert_eq!(at(24), "loading...q quit...error");
    }

    #[test]
    fn an_open_prompt_has_its_width_first_and_all_that_is_left() {
        let prompt = Piece::prompt(Slot::Filter, "Filter: ");
        let notice = said(Slot::Notice, "a notice longer than it gets");
        let width = |width: usize, others: &[Piece]| {
            let pieces = [std::slice::from_ref(&prompt), others].concat();
            fit(&pieces, &[], width)[0].width
        };
        assert_eq!(width(80, &[]), 80);
        assert_eq!(width(80, &[said(Slot::Errors, "error")]), 72);
        // Ahead of every notice, which has what it leaves.
        assert_eq!(width(40, std::slice::from_ref(&notice)), PROMPT_WIDTH);
        assert_eq!(width(10, &[notice]), 10);
    }

    #[test]
    fn hints_are_muted_and_the_rest_of_the_status_bar_is_not() {
        let config = Config::from_str(
            "[views.v.list]\ncommand = \"true\"\n[keybindings]\n\"q\" = \"quit\"\n",
        )
        .unwrap();
        let mut hinted = App::new(config, None, None);
        let colors = |app: &App| {
            let mut terminal = Terminal::new(TestBackend::new(30, 1)).unwrap();
            terminal
                .draw(|frame| draw_status(frame, frame.area(), app))
                .unwrap();
            let buffer = terminal.backend().buffer();
            (0..30).map(|x| buffer[(x, 0)].fg).collect::<Vec<_>>()
        };
        let muted = hinted.theme().style("muted").fg.unwrap();
        let status = hinted.theme().style("status").fg.unwrap();
        assert_eq!(colors(&hinted), vec![muted; 30]);

        hinted.view.operations_done_at = Some(std::time::SystemTime::now());
        // `✓ Done │ q quit`
        let beside = colors(&hinted);
        assert_eq!(beside[..9], [status; 9]);
        assert_eq!(beside[9..15], [muted; 6]);
    }

    /// An app with these errors, `e` showing them.
    fn failed(errors: &[(&str, &str)]) -> App {
        let config = Config::from_str(
            "[views.v.list]\ncommand = \"true\"\n[keybindings]\n\"e\" = \"show_errors\"\n",
        )
        .unwrap();
        let mut app = App::new(config, None, None);
        for (name, message) in errors {
            app.errors
                .push_back((name.to_string(), message.to_string()));
        }
        app
    }

    #[test]
    fn errors_shorten_to_their_count_and_the_key() {
        let app = failed(&[("x", "no"), ("alpha", "it broke in some long way")]);
        let errors = piece(&app, Slot::Errors).unwrap();
        let at = |width| errors.within(width).map(|(_, text)| text);
        let says = |text: &str| Some(text.to_string());
        assert_eq!(
            at(60),
            says("⚠ alpha: it broke in some long way (2 total) · e to show")
        );
        assert_eq!(at(40), says("⚠ alpha: it broke… (2 total) · e to show"));
        // Too little of it to say beside the total, which goes first.
        assert_eq!(at(39), says("⚠ alpha: it broke in some… · e to show"));
        assert_eq!(at(30), says("⚠ alpha: it broke… · e to show"));
        // Then which item it was, and then how many.
        assert_eq!(at(29), says("⚠ alpha · e to show"));
        assert_eq!(at(18), says("⚠ 2 · e to show"));
        assert_eq!(at(14), says("⚠ 2"));
        assert_eq!(at(2), None);
    }

    #[test]
    fn an_errors_message_is_capped_without_splitting_a_character() {
        // One character of two cells, made of several.
        let family = "👩\u{200d}👩\u{200d}👧";
        let shown = |before: usize| {
            let message = format!("{}{family}bbbb", "a".repeat(before));
            let app = failed(&[("x", &message)]);
            let errors = piece(&app, Slot::Errors).unwrap();
            errors.within(usize::MAX).unwrap().1
        };
        let says = |line: String| format!("⚠ x: {line}… (1 total) · e to show");
        assert_eq!(shown(37), says(format!("{}{family}", "a".repeat(37))));
        assert_eq!(shown(38), says("a".repeat(38)));
    }

    #[test]
    fn hints_drop_whole_ones_from_the_end() {
        let app = failed(&[]);
        let hints = piece(&app, Slot::Hints).unwrap();
        let at = |width| hints.within(width).map(|(_, text)| text);
        // `e` is the only key this config binds, and it has no hint.
        assert_eq!(at(80), None);
        let config = Config::from_str(
            "[views.v.list]\ncommand = \"true\"\n\
             [keybindings]\n\"/\" = \"search\"\n\"q\" = \"quit\"\n",
        )
        .unwrap();
        let hints = piece(&App::new(config, None, None), Slot::Hints).unwrap();
        let at = |width| hints.within(width).map(|(_, text)| text);
        assert_eq!(at(17).as_deref(), Some("/ search · q quit"));
        assert_eq!(at(16).as_deref(), Some("/ search"));
        assert_eq!(at(7), None);
    }

    #[test]
    fn moving_the_filter_to_the_title_bar_takes_only_a_change_of_list() {
        let config = Config::from_str(
            "border = \"full\"\n[views.v.list]\ncommand = \"true\"\n\
             [views.v.sorts.name]\nfield = \"name\"\n",
        )
        .unwrap();
        let mut app = App::new(config, None, None);
        app.filtering = true;
        app.filter_textarea.insert_str("an");
        let bar = Bar {
            left: &[Slot::Title, Slot::Filter],
            right: &[Slot::Sort],
        };
        let top = |app: &App| {
            let mut terminal = Terminal::new(TestBackend::new(40, 3)).unwrap();
            terminal
                .draw(|frame| draw_title_bar(frame, frame.area(), app, &bar))
                .unwrap();
            let buffer = terminal.backend().buffer();
            (0..40).map(|x| buffer[(x, 0)].symbol()).collect::<String>()
        };
        // The box's rule doesn't show through the input.
        assert_eq!(top(&app), "  v · 0 / 0   Filter: an                ");
    }
}
