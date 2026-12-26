//! Moving through what doesn't fit in a popup.

use std::cell::Cell;
use std::ops::Range;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// A step through what doesn't fit: the lines of a popup's text, or the entries
/// of a picker.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Move {
    Up,
    Down,
    PageUp,
    PageDown,
    Top,
    Bottom,
}

impl Move {
    /// The move of a key that means it in every popup, whatever is bound.
    pub fn of(code: KeyCode) -> Option<Move> {
        match code {
            KeyCode::Up => Some(Move::Up),
            KeyCode::Down => Some(Move::Down),
            KeyCode::PageUp => Some(Move::PageUp),
            KeyCode::PageDown => Some(Move::PageDown),
            KeyCode::Home => Some(Move::Top),
            KeyCode::End => Some(Move::Bottom),
            _ => None,
        }
    }

    /// The move of a key where letters are text, in a picker or the filter
    /// prompt, where Ctrl makes some letters move too.
    pub fn while_typing(key: KeyEvent) -> Option<Move> {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Char('p' | 'k') if control => Some(Move::Up),
            KeyCode::Char('n' | 'j') if control => Some(Move::Down),
            code => Move::of(code),
        }
    }

    /// Where this goes from `at`, when `shown` fit at once and `last` is as far
    /// as there is to go. A page is what's shown less one, which stays in view.
    pub fn apply(self, at: usize, shown: usize, last: usize) -> usize {
        let page = shown.saturating_sub(1).max(1);
        let to = match self {
            Move::Up => at.saturating_sub(1),
            Move::Down => at.saturating_add(1),
            Move::PageUp => at.saturating_sub(page),
            Move::PageDown => at.saturating_add(page),
            Move::Top => 0,
            Move::Bottom => last,
        };
        to.min(last)
    }
}

/// How far down a popup's text has been scrolled. It starts at the top and goes
/// away with the popup.
///
/// The popup wraps its text to its width as it draws, which is when it's known
/// how long the text is and how much of it fits, so keys go by the last draw.
#[derive(Debug, Default)]
pub struct Scroll {
    /// The first line shown.
    top: Cell<usize>,
    /// How many lines fit.
    shown: Cell<usize>,
    /// The furthest down `top` goes.
    end: Cell<usize>,
}

impl Scroll {
    pub fn go(&self, movement: Move) {
        let top = movement.apply(self.top.get(), self.shown.get(), self.end.get());
        self.top.set(top);
    }

    pub fn to_top(&self) {
        self.top.set(0);
    }

    /// Which of `lines` lines to draw where `shown` fit. An offset now past the
    /// end, after a resize or with less text, comes back to it.
    pub fn window(&self, lines: usize, shown: usize) -> Range<usize> {
        let end = lines.saturating_sub(shown);
        let top = self.top.get().min(end);
        self.top.set(top);
        self.shown.set(shown);
        self.end.set(end);
        top..(top + shown).min(lines)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_stop_at_both_ends_and_a_page_keeps_one_line() {
        let scroll = Scroll::default();
        assert_eq!(scroll.window(20, 6), 0..6);

        scroll.go(Move::Up);
        assert_eq!(scroll.window(20, 6), 0..6);
        scroll.go(Move::Down);
        assert_eq!(scroll.window(20, 6), 1..7);
        scroll.go(Move::PageDown);
        assert_eq!(scroll.window(20, 6), 6..12);
        scroll.go(Move::PageUp);
        assert_eq!(scroll.window(20, 6), 1..7);
        scroll.go(Move::Bottom);
        assert_eq!(scroll.window(20, 6), 14..20);
        // Past the end stays there, so the next step up counts.
        scroll.go(Move::Down);
        scroll.go(Move::PageDown);
        scroll.go(Move::Up);
        assert_eq!(scroll.window(20, 6), 13..19);
        scroll.go(Move::Top);
        assert_eq!(scroll.window(20, 6), 0..6);
    }

    #[test]
    fn the_offset_comes_back_when_there_is_less_below_it() {
        let scroll = Scroll::default();
        scroll.window(20, 6);
        scroll.go(Move::Bottom);

        // Taller, then shorter text, then all of it fitting.
        assert_eq!(scroll.window(20, 10), 10..20);
        assert_eq!(scroll.window(12, 10), 2..12);
        assert_eq!(scroll.window(4, 10), 0..4);
        scroll.go(Move::Down);
        assert_eq!(scroll.window(4, 10), 0..4);
    }

    #[test]
    fn a_page_moves_even_where_one_line_fits() {
        let scroll = Scroll::default();
        scroll.window(5, 1);
        scroll.go(Move::PageDown);
        assert_eq!(scroll.window(5, 1), 1..2);
    }
}
