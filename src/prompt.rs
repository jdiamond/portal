/// What is being typed along the bottom, for a filter or a search.
use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Style;
use ratatui_textarea::{CursorMove, TextArea};
use tokio::time::Instant;

use crate::keymap::Action;
use crate::search::SearchDirection;
use crate::ui::scroll::Move;

/// The prompt that is open. With none, nothing is being typed.
pub(crate) struct Prompt {
    input: TextArea<'static>,
    kind: Kind,
}

enum Kind {
    Filter {
        /// When the text last changed, while it waits out a debounce.
        typed_at: Option<Instant>,
        /// Whether it opened with its view, not by a key.
        unasked: bool,
    },
    Search(SearchStart),
}

/// How things were when a search prompt opened: where the search looks from,
/// and what cancelling it goes back to.
pub(crate) struct SearchStart {
    pub query: String,
    pub direction: SearchDirection,
    /// The ID of the row the cursor was on, which a new list may move.
    pub origin: Option<String>,
    /// Whether the cursor was staying with that row.
    pub held: bool,
}

/// What a key at a prompt did.
#[derive(Debug, PartialEq)]
pub(crate) enum PromptOutcome {
    /// `Enter`, with this text.
    Entered(String),
    /// The prompt was given up.
    Cancelled,
    /// The list's cursor is to move this many rows, with the prompt left as it
    /// is.
    Step(isize),
    /// Text for the list to follow: a filter's when the key changed it, and a
    /// search's after any key, as rows may have come that it matches.
    Follow(String),
    /// Nothing for the list to do.
    Stay,
}

impl Prompt {
    /// A filter prompt, ready to type at the end of `text`.
    pub(crate) fn filter(style: Style, text: String) -> Self {
        Self {
            input: input(style, text),
            kind: Kind::Filter {
                typed_at: None,
                unasked: false,
            },
        }
    }

    /// A search prompt, which starts empty.
    pub(crate) fn search(style: Style, start: SearchStart) -> Self {
        Self {
            input: input(style, String::new()),
            kind: Kind::Search(start),
        }
    }

    pub(crate) fn is_filter(&self) -> bool {
        matches!(self.kind, Kind::Filter { .. })
    }

    /// Whether this is a filter prompt nobody asked for.
    pub(crate) fn unasked(&self) -> bool {
        matches!(self.kind, Kind::Filter { unasked: true, .. })
    }

    pub(crate) fn set_unasked(&mut self, to: bool) {
        if let Kind::Filter { unasked, .. } = &mut self.kind {
            *unasked = to;
        }
    }

    pub(crate) fn text(&self) -> &str {
        &self.input.lines()[0]
    }

    /// The text and its cursor, to draw.
    pub(crate) fn widget(&self) -> &TextArea<'static> {
        &self.input
    }

    /// Take a key, where `bound` is what it does in the list.
    pub(crate) fn key(&mut self, key: KeyEvent, bound: Option<Action>) -> PromptOutcome {
        let search = !self.is_filter();
        // Typed characters are text, so only other keys can clear.
        let text = matches!(key.code, KeyCode::Char(_))
            && !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        let clears = !text
            && match bound {
                Some(Action::Clear | Action::ClearFilter) => true,
                Some(Action::ClearSearch) => search,
                _ => false,
            };
        // `Esc` cancels a search whatever it's bound to.
        if clears || search && key.code == KeyCode::Esc {
            return PromptOutcome::Cancelled;
        }
        // A filter narrows the list to choose from, so keys move through it. A
        // search's cursor shows the match, so there they stay the text box's.
        if !search {
            match Move::while_typing(key) {
                Some(Move::Up) => return PromptOutcome::Step(-1),
                Some(Move::Down) => return PromptOutcome::Step(1),
                _ => {}
            }
        }
        if enters(key) {
            return PromptOutcome::Entered(self.text().into());
        }
        // The text is compared because `input` doesn't report every change.
        let before = self.text().to_string();
        self.input.input(key);
        self.changed_from(&before)
    }

    /// Take pasted text, which must be one line, at the text cursor.
    pub(crate) fn paste(&mut self, text: &str) -> PromptOutcome {
        let before = self.text().to_string();
        self.input.insert_str(text);
        self.changed_from(&before)
    }

    /// What the list is to do now that the text may differ from `before`.
    fn changed_from(&self, before: &str) -> PromptOutcome {
        // Moving in a filter's text mustn't restart its debounce.
        if !self.is_filter() || self.text() != before {
            PromptOutcome::Follow(self.text().into())
        } else {
            PromptOutcome::Stay
        }
    }

    /// Start a filter's debounce over, or drop it. A search has none.
    pub(crate) fn set_waiting(&mut self, waiting: bool) {
        if let Kind::Filter { typed_at, .. } = &mut self.kind {
            *typed_at = waiting.then(Instant::now);
        }
    }

    /// How much longer a filter waits out this debounce, if it is waiting.
    pub(crate) fn wait_left(&self, debounce: Duration) -> Option<Duration> {
        match self.kind {
            Kind::Filter { typed_at, .. } => {
                typed_at.map(|at| debounce.saturating_sub(at.elapsed()))
            }
            Kind::Search(_) => None,
        }
    }

    pub(crate) fn search_start(&self) -> Option<&SearchStart> {
        match &self.kind {
            Kind::Search(start) => Some(start),
            Kind::Filter { .. } => None,
        }
    }

    /// Close a search prompt, keeping what it started from.
    pub(crate) fn into_search_start(self) -> Option<SearchStart> {
        match self.kind {
            Kind::Search(start) => Some(start),
            Kind::Filter { .. } => None,
        }
    }

    /// Have a search look from this row, with the cursor staying on it.
    pub(crate) fn start_from(&mut self, id: String) {
        if let Kind::Search(start) = &mut self.kind {
            start.origin = Some(id);
            start.held = true;
        }
    }
}

/// Pasted text as one line, as a prompt and a picker's query take it: line
/// breaks, tabs, and other control characters each part words, and the spaces
/// beside them and at either end are dropped, as a filter matches every one.
pub(crate) fn one_line(text: &str) -> String {
    let pieces = text.split(char::is_control).map(str::trim);
    let pieces: Vec<&str> = pieces.filter(|piece| !piece.is_empty()).collect();
    pieces.join(" ")
}

/// Whether a key is `Enter` to a prompt: that, or one the text box would take
/// as a line break, when only the first line is shown and used. Some terminals
/// report `Ctrl+M` apart from `Enter`.
fn enters(key: KeyEvent) -> bool {
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let control = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.code {
        KeyCode::Enter => true,
        KeyCode::Char('m') => control && !alt,
        KeyCode::Char('\n' | '\r') => !control && !alt,
        _ => false,
    }
}

/// An input with the text cursor at the end of `text`.
fn input(style: Style, text: String) -> TextArea<'static> {
    let mut input = TextArea::new(vec![text]);
    input.set_style(style);
    input.move_cursor(CursorMove::End);
    input
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter(text: &str) -> Prompt {
        Prompt::filter(Style::default(), text.into())
    }

    fn search() -> Prompt {
        let start = SearchStart {
            query: "old".into(),
            direction: SearchDirection::Forward,
            origin: None,
            held: false,
        };
        Prompt::search(Style::default(), start)
    }

    fn press(prompt: &mut Prompt, code: KeyCode) -> PromptOutcome {
        prompt.key(KeyEvent::new(code, KeyModifiers::NONE), None)
    }

    fn follow(text: &str) -> PromptOutcome {
        PromptOutcome::Follow(text.into())
    }

    #[test]
    fn a_filter_is_typed_at_the_end_of_its_text_and_a_search_starts_empty() {
        assert_eq!(press(&mut filter("ab"), KeyCode::Char('c')), follow("abc"));
        assert_eq!(press(&mut search(), KeyCode::Char('c')), follow("c"));
    }

    #[test]
    fn a_filter_follows_changes_and_a_search_follows_every_key() {
        let mut prompt = filter("ab");
        assert_eq!(press(&mut prompt, KeyCode::Left), PromptOutcome::Stay);
        assert_eq!(press(&mut prompt, KeyCode::Char('x')), follow("axb"));

        let mut prompt = search();
        press(&mut prompt, KeyCode::Char('a'));
        assert_eq!(press(&mut prompt, KeyCode::Left), follow("a"));
    }

    #[test]
    fn enter_gives_the_text_unless_it_is_bound_to_clear() {
        for mut prompt in [filter(""), search()] {
            press(&mut prompt, KeyCode::Char('a'));
            let entered = PromptOutcome::Entered("a".into());
            assert_eq!(press(&mut prompt, KeyCode::Enter), entered);
            let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
            let outcome = prompt.key(enter, Some(Action::Clear));
            assert_eq!(outcome, PromptOutcome::Cancelled);
        }
    }

    fn control(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }

    fn arrow(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn keys_that_move_step_the_list_and_leave_a_filters_text_alone() {
        let up = [arrow(KeyCode::Up), control('p'), control('k')];
        let down = [arrow(KeyCode::Down), control('n'), control('j')];
        for (keys, rows) in [(up, -1), (down, 1)] {
            for key in keys {
                // With the text cursor in the middle, where `Ctrl+K` and
                // `Ctrl+J` would each delete some.
                let mut prompt = filter("ab");
                press(&mut prompt, KeyCode::Left);
                assert_eq!(prompt.key(key, None), PromptOutcome::Step(rows), "{key:?}");
                assert_eq!(press(&mut prompt, KeyCode::Char('x')), follow("axb"));
            }
        }
    }

    #[test]
    fn a_search_and_the_keys_that_move_in_the_text_dont_step_the_list() {
        let mut prompt = search();
        press(&mut prompt, KeyCode::Char('a'));
        press(&mut prompt, KeyCode::Char('b'));
        press(&mut prompt, KeyCode::Left);
        for key in [arrow(KeyCode::Up), arrow(KeyCode::Down), control('n')] {
            assert_eq!(prompt.key(key, None), follow("ab"), "{key:?}");
        }
        assert_eq!(prompt.key(control('k'), None), follow("a"));

        for code in [
            KeyCode::PageUp,
            KeyCode::PageDown,
            KeyCode::Home,
            KeyCode::End,
        ] {
            assert_eq!(
                press(&mut filter("ab"), code),
                PromptOutcome::Stay,
                "{code:?}"
            );
        }
    }

    #[test]
    fn a_key_that_would_break_the_line_is_enter() {
        for key in [
            control('m'),
            arrow(KeyCode::Char('\n')),
            arrow(KeyCode::Char('\r')),
        ] {
            for mut prompt in [filter("ab"), search()] {
                press(&mut prompt, KeyCode::Char('c'));
                press(&mut prompt, KeyCode::Left);
                let text = prompt.text().to_string();
                let entered = PromptOutcome::Entered(text);
                assert_eq!(prompt.key(key, None), entered, "{key:?}");
                assert_eq!(prompt.widget().lines().len(), 1);
            }
        }
    }

    #[test]
    fn pasted_text_becomes_one_line() {
        for (pasted, line) in [
            ("apple", "apple"),
            ("apple\n", "apple"),
            ("apple\r", "apple"),
            ("apple\r\n", "apple"),
            ("apple\npie", "apple pie"),
            ("apple\r\npie\r\n", "apple pie"),
            ("\n\napple\n\n\tpie\u{1b}", "apple pie"),
            (" two  spaces ", "two  spaces"),
            ("apple  \n    pie", "apple pie"),
            ("   ", ""),
            ("\r\n\t", ""),
            ("", ""),
        ] {
            assert_eq!(one_line(pasted), line, "{pasted:?}");
        }
    }

    #[test]
    fn a_paste_goes_in_at_the_text_cursor_in_place_of_a_selection() {
        for mut prompt in [filter(""), search()] {
            prompt.paste("ad");
            press(&mut prompt, KeyCode::Left);
            assert_eq!(prompt.paste("bc"), follow("abcd"));
            prompt.key(KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT), None);
            assert_eq!(prompt.paste("x y"), follow("abx yd"));
        }
    }

    #[test]
    fn keys_that_clear_cancel_unless_they_are_text() {
        let esc = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
        let ctrl_u = KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL);
        let alt_u = KeyEvent::new(KeyCode::Char('u'), KeyModifiers::ALT);
        let u = KeyEvent::new(KeyCode::Char('u'), KeyModifiers::NONE);
        // Whether a filter and a search are cancelled by it.
        for (key, bound, filtering, searching) in [
            (esc, Some(Action::Clear), true, true),
            (esc, None, false, true),
            (esc, Some(Action::Quit), false, true),
            (ctrl_u, Some(Action::Clear), true, true),
            (ctrl_u, Some(Action::ClearFilter), true, true),
            (ctrl_u, Some(Action::ClearSearch), false, true),
            (alt_u, Some(Action::Clear), true, true),
            (u, Some(Action::Clear), false, false),
        ] {
            for (mut prompt, cancels) in [(filter(""), filtering), (search(), searching)] {
                let outcome = prompt.key(key, bound.clone());
                assert_eq!(
                    outcome == PromptOutcome::Cancelled,
                    cancels,
                    "{key:?} {bound:?}, filter: {}",
                    prompt.is_filter()
                );
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn only_a_filter_waits_out_a_debounce() {
        let debounce = Duration::from_millis(100);
        let mut prompt = filter("");
        assert_eq!(prompt.wait_left(debounce), None);

        prompt.set_waiting(true);
        tokio::time::advance(Duration::from_millis(30)).await;
        assert_eq!(prompt.wait_left(debounce), Some(Duration::from_millis(70)));
        tokio::time::advance(debounce).await;
        assert_eq!(prompt.wait_left(debounce), Some(Duration::ZERO));
        prompt.set_waiting(false);
        assert_eq!(prompt.wait_left(debounce), None);

        let mut prompt = search();
        prompt.set_waiting(true);
        assert_eq!(prompt.wait_left(debounce), None);
    }

    #[test]
    fn only_a_search_has_a_row_to_start_from() {
        let mut prompt = search();
        prompt.start_from("bee".into());
        let start = prompt.into_search_start().unwrap();
        assert_eq!((start.origin.as_deref(), start.held), (Some("bee"), true));
        assert_eq!(start.query, "old");

        let mut prompt = filter("");
        prompt.start_from("bee".into());
        assert!(prompt.search_start().is_none());
    }
}
