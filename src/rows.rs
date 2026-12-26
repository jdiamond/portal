//! Which of a view's items the list shows, in what order, and where the cursor
//! is among them.

use std::cell::Cell;
use std::cmp::Ordering;

/// The items a filter leaves, by index: the best matches first, then as the
/// sort says, then as listed.
#[derive(Default)]
pub(crate) struct Rows {
    /// The items shown, in order.
    order: Vec<usize>,
    /// How well each item matches the filter, for every item placed so far, or
    /// None where the filter leaves it out.
    matches: Vec<Option<u16>>,
    /// The item last looked up and its row, since the list and the status bar
    /// keep asking for the cursor's.
    found: Cell<Option<(usize, usize)>>,
    /// The item the cursor is on, which may not be among those shown.
    cursor: usize,
    /// Whether the cursor stays with its item, as it does once the user moves
    /// it or uses it where it is. Until then it stays on the top row while
    /// listed items stream in.
    held: bool,
    /// How many rows fit, as of the last draw.
    rows_on_screen: Cell<usize>,
}

/// What decides where a row goes. No two rows are equal, so there is one order.
struct Ranked<K> {
    score: u16,
    key: K,
    index: usize,
}

impl Rows {
    /// The items shown, in order.
    pub(crate) fn indices(&self) -> &[usize] {
        &self.order
    }

    /// Whether no item has been placed, shown or not, since the last `clear`.
    pub(crate) fn is_blank(&self) -> bool {
        self.matches.is_empty()
    }

    /// Whether an item is among those shown.
    pub(crate) fn contains(&self, index: usize) -> bool {
        self.matches.get(index).is_some_and(Option::is_some)
    }

    /// Which row an item is on, if it's shown.
    pub(crate) fn position(&self, index: usize) -> Option<usize> {
        if let Some((item, row)) = self.found.get()
            && item == index
        {
            return Some(row);
        }
        let shown = self.contains(index);
        let row = shown.then(|| self.order.iter().position(|&item| item == index))??;
        self.found.set(Some((index, row)));
        Some(row)
    }

    /// The item the cursor is on, whether or not it's shown.
    pub(crate) fn cursor(&self) -> usize {
        self.cursor
    }

    /// The item the cursor is on, if it's shown.
    pub(crate) fn current(&self) -> Option<usize> {
        self.contains(self.cursor).then_some(self.cursor)
    }

    /// The row the cursor is on, if its item is shown.
    pub(crate) fn cursor_row(&self) -> Option<usize> {
        self.position(self.cursor)
    }

    /// Whether the cursor stays with its item rather than on the top row.
    pub(crate) fn is_held(&self) -> bool {
        self.held
    }

    /// The user went to an item, so the cursor stays with it.
    pub(crate) fn go_to(&mut self, item: usize) {
        self.cursor = item;
        self.held = true;
    }

    /// The user moved up or down, as far as there are rows. With none shown
    /// there is nowhere to go, so the cursor keeps its item, held or not.
    pub(crate) fn step(&mut self, delta: isize) {
        if self.order.is_empty() {
            return;
        }
        let row = self.cursor_row();
        self.put_on_row(row.map_or(0, |row| row.saturating_add_signed(delta)));
        self.held = true;
    }

    /// The user went to the top, so the cursor follows the top row again. With
    /// no rows it stays on its item until there is one.
    pub(crate) fn go_to_top(&mut self) {
        self.held = false;
        if let Some(&first) = self.order.first() {
            self.cursor = first;
        }
    }

    /// The cursor was used where it is, so it stays with that item.
    pub(crate) fn hold(&mut self) {
        self.held = true;
    }

    /// Put the cursor on an item, without that holding it there or letting it
    /// go: the rows moved under it, or something else is about to use it.
    pub(crate) fn put(&mut self, item: usize) {
        self.cursor = item;
    }

    /// The same, on the item on this row, or on the last row if there are fewer.
    pub(crate) fn put_on_row(&mut self, row: usize) {
        let row = row.min(self.order.len().saturating_sub(1));
        self.cursor = self.order.get(row).copied().unwrap_or(0);
    }

    /// Put the cursor on the top row if its item isn't shown.
    pub(crate) fn keep_shown(&mut self) {
        if self.current().is_none() {
            self.put_on_row(0);
        }
    }

    /// Put the cursor back as it was, on its item and held or not.
    pub(crate) fn restore(&mut self, item: usize, held: bool) {
        self.cursor = item;
        self.held = held;
    }

    /// Start again, with no item to stay with.
    pub(crate) fn forget_cursor(&mut self) {
        self.cursor = 0;
        self.held = false;
    }

    /// Say how many rows fit, which only drawing can tell.
    pub(crate) fn set_rows_on_screen(&self, rows: usize) {
        self.rows_on_screen.set(rows);
    }

    /// Take as many rows to fit as another's, which was on the same screen.
    pub(crate) fn fit_as(&self, other: &Rows) {
        self.rows_on_screen.set(other.rows_on_screen.get());
    }

    /// How many rows make a screenful, which is one until it has been drawn.
    pub(crate) fn screenful(&self) -> usize {
        self.rows_on_screen.get().max(1)
    }

    /// The items the list is showing, which scrolls only as far as it must to
    /// keep the cursor in view.
    pub(crate) fn on_screen(&self) -> &[usize] {
        let rows = self.rows_on_screen.get();
        let start = (self.cursor_row().unwrap_or_default() + 1).saturating_sub(rows);
        let end = (start + rows).min(self.order.len());
        &self.order[start.min(end)..end]
    }

    /// Forget which items are shown, to place them all afresh. The cursor stays
    /// on its item.
    pub(crate) fn clear(&mut self) {
        self.order.clear();
        self.matches.clear();
        self.found.set(None);
    }

    /// Take over the items placed in `other`, which is left blank. The cursor
    /// is this one's still.
    pub(crate) fn take_placed(&mut self, other: &mut Rows) {
        self.order = std::mem::take(&mut other.order);
        self.matches = std::mem::take(&mut other.matches);
        self.found.set(None);
    }

    /// Put new or changed items where they belong, leaving the order of the
    /// others alone, so that a list read a little at a time isn't sorted afresh
    /// each time. `items` are in order without repeats. Returns whether every
    /// row that was there is still where it was.
    pub(crate) fn place<K>(
        &mut self,
        items: &[usize],
        mut score: impl FnMut(usize) -> Option<u16>,
        key: impl Fn(usize) -> K,
        compare: impl Fn(&K, &K) -> Ordering,
    ) -> bool {
        let Some(&last) = items.last() else {
            return true;
        };
        self.found.set(None);
        let moved = items.iter().any(|&index| self.contains(index));
        if moved {
            self.order
                .retain(|index| items.binary_search(index).is_err());
        }
        if self.matches.len() <= last {
            self.matches.resize(last + 1, None);
        }
        for &index in items {
            self.matches[index] = score(index);
        }

        let matches = &self.matches;
        let ranked = |index: usize| {
            matches[index].map(|score| Ranked {
                score,
                key: key(index),
                index,
            })
        };
        let order = |a: &Ranked<K>, b: &Ranked<K>| {
            (b.score.cmp(&a.score))
                .then_with(|| compare(&a.key, &b.key))
                .then(a.index.cmp(&b.index))
        };
        let mut placed: Vec<Ranked<K>> = items.iter().filter_map(|&index| ranked(index)).collect();
        placed.sort_by(order);

        // How many of `rows` come before `row`.
        let before = |rows: &[usize], row: &Ranked<K>| {
            rows.partition_point(|&index| {
                ranked(index).is_some_and(|other| order(&other, row).is_lt())
            })
        };
        let Some(first) = placed.first() else {
            return !moved;
        };
        let after = self.order.split_off(before(&self.order, first));
        let appended = after.is_empty();
        merge(&after, &placed, &before, &mut self.order);
        appended && !moved
    }
}

/// Add `rows` to `merged` with `placed` among them, given how many of some rows
/// come before another. Both are in order, so where the middle one goes says
/// which rows the others can be among, which takes far fewer comparisons than
/// looking for each among them all.
fn merge<K>(
    rows: &[usize],
    placed: &[Ranked<K>],
    before: &impl Fn(&[usize], &Ranked<K>) -> usize,
    merged: &mut Vec<usize>,
) {
    let middle = placed.len() / 2;
    let Some(row) = placed.get(middle) else {
        merged.extend_from_slice(rows);
        return;
    };
    let (earlier, later) = rows.split_at(before(rows, row));
    merge(earlier, &placed[..middle], before, merged);
    merged.push(row.index);
    merge(later, &placed[middle + 1..], before, merged);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Place items by their keys, where a multiple of ten is filtered out and
    /// the hundreds are the filter's score.
    fn place(rows: &mut Rows, keys: &[u16], items: &[usize]) -> bool {
        let score = |index: usize| (!keys[index].is_multiple_of(10)).then(|| keys[index] / 100);
        rows.place(items, score, |index| keys[index] % 100, u16::cmp)
    }

    #[test]
    fn placing_a_few_at_a_time_comes_to_the_same_as_all_at_once() {
        // Every order of scores, keys, ties, and rows left out.
        let keys: Vec<u16> = (0..500u32).map(|i| (i * 7919 % 331) as u16).collect();
        let all: Vec<usize> = (0..keys.len()).collect();
        let mut whole = Rows::default();
        place(&mut whole, &keys, &all);
        let mut expected: Vec<usize> = all
            .iter()
            .copied()
            .filter(|&i| !keys[i].is_multiple_of(10))
            .collect();
        expected.sort_by_key(|&i| (std::cmp::Reverse(keys[i] / 100), keys[i] % 100));
        assert_eq!(whole.indices(), expected);

        for size in [1, 7, 499] {
            let mut rows = Rows::default();
            for batch in all.chunks(size) {
                place(&mut rows, &keys, batch);
            }
            assert_eq!(rows.indices(), expected, "{size} at a time");
        }
    }

    #[test]
    fn a_changed_item_moves_comes_and_goes() {
        let mut keys = vec![1, 2, 3, 4];
        let mut rows = Rows::default();
        assert!(place(&mut rows, &keys, &[0, 1, 2, 3]));
        assert_eq!(rows.indices(), [0, 1, 2, 3]);
        assert_eq!(rows.position(0), Some(0));

        keys[0] = 9;
        assert!(!place(&mut rows, &keys, &[0]));
        assert_eq!(rows.indices(), [1, 2, 3, 0]);
        assert_eq!(rows.position(0), Some(3), "looked up again once it moves");
        keys[2] = 10;
        assert!(!place(&mut rows, &keys, &[2]));
        assert_eq!(rows.indices(), [1, 3, 0]);
        assert!(!rows.contains(2));
        assert_eq!((rows.position(2), rows.position(3)), (None, Some(1)));
        keys[2] = 1;
        place(&mut rows, &keys, &[2]);
        assert_eq!(rows.indices(), [2, 1, 3, 0]);
        assert_eq!(rows.position(0), Some(3));
        rows.clear();
        assert_eq!(rows.position(0), None);
    }

    #[test]
    fn it_says_whether_rows_were_only_added_at_the_end() {
        let keys = [5, 6, 10, 7, 1];
        let mut rows = Rows::default();
        assert!(place(&mut rows, &keys, &[0, 1]));
        assert!(place(&mut rows, &keys, &[]));
        assert!(place(&mut rows, &keys, &[2]), "left out");
        assert!(place(&mut rows, &keys, &[3]));
        assert!(!place(&mut rows, &keys, &[4]));
        assert!(!place(&mut rows, &keys, &[0]), "its row may have changed");
    }

    /// Four items in the order 3, 1, 0, with 2 left out.
    fn four() -> Rows {
        let mut rows = Rows::default();
        place(&mut rows, &[3, 2, 10, 1], &[0, 1, 2, 3]);
        assert_eq!(rows.indices(), [3, 1, 0]);
        rows
    }

    /// The cursor's item, its row if it's shown, and whether it's held.
    fn cursor(rows: &Rows) -> (usize, Option<usize>, bool) {
        (rows.cursor(), rows.cursor_row(), rows.is_held())
    }

    #[test]
    fn going_somewhere_holds_the_cursor_and_going_to_the_top_lets_go() {
        let mut rows = four();
        assert_eq!(cursor(&rows), (0, Some(2), false));
        rows.go_to_top();
        assert_eq!(cursor(&rows), (3, Some(0), false));
        rows.go_to(1);
        assert_eq!(cursor(&rows), (1, Some(1), true));
        rows.go_to_top();
        assert_eq!(cursor(&rows), (3, Some(0), false));
        rows.hold();
        assert_eq!(cursor(&rows), (3, Some(0), true));
    }

    #[test]
    fn stepping_stops_at_either_end_and_holds_even_there() {
        let mut rows = four();
        rows.go_to_top();
        rows.step(-1);
        assert_eq!(cursor(&rows), (3, Some(0), true));
        rows.step(1);
        assert_eq!(cursor(&rows), (1, Some(1), true));
        rows.step(5);
        assert_eq!(cursor(&rows), (0, Some(2), true));
        // From an item that isn't shown, it's to the top row either way.
        rows.put(2);
        rows.step(1);
        assert_eq!(cursor(&rows), (3, Some(0), true));
    }

    #[test]
    fn stepping_with_no_rows_shown_changes_nothing() {
        for held in [false, true] {
            let mut rows = four();
            rows.restore(1, held);
            rows.clear();
            rows.step(1);
            rows.step(-1);
            assert_eq!(cursor(&rows), (1, None, held));
        }
    }

    #[test]
    fn putting_the_cursor_somewhere_neither_holds_it_nor_lets_go() {
        for held in [false, true] {
            let mut rows = four();
            rows.restore(0, held);
            rows.put(1);
            assert_eq!(cursor(&rows), (1, Some(1), held));
            rows.put_on_row(2);
            assert_eq!(cursor(&rows), (0, Some(2), held));
            rows.put_on_row(9);
            assert_eq!(cursor(&rows), (0, Some(2), held), "the last row");
            rows.keep_shown();
            assert_eq!(cursor(&rows), (0, Some(2), held), "it shows");
            rows.put(2);
            assert_eq!((rows.current(), cursor(&rows)), (None, (2, None, held)));
            rows.keep_shown();
            assert_eq!(cursor(&rows), (3, Some(0), held));
        }
    }

    #[test]
    fn the_cursor_stays_on_its_item_while_the_rows_are_replaced() {
        let mut rows = four();
        rows.go_to(1);
        assert_eq!(rows.cursor_row(), Some(1));
        rows.clear();
        assert_eq!(cursor(&rows), (1, None, true));
        place(&mut rows, &[1, 2], &[0, 1]);
        assert_eq!(cursor(&rows), (1, Some(1), true));
        // With no rows there is none to go to, and then it is on the first.
        rows.clear();
        rows.go_to_top();
        assert_eq!(cursor(&rows), (1, None, false));
        rows.keep_shown();
        assert_eq!(rows.cursor(), 0);
        rows.go_to(1);
        rows.forget_cursor();
        assert_eq!(cursor(&rows), (0, None, false));
    }

    #[test]
    fn what_is_on_screen_scrolls_only_to_keep_the_cursor_in_view() {
        let mut rows = four();
        rows.go_to_top();
        assert_eq!(rows.on_screen(), [0; 0], "nothing is drawn yet");
        assert_eq!(rows.screenful(), 1);
        rows.set_rows_on_screen(2);
        assert_eq!(rows.screenful(), 2);
        assert_eq!(rows.on_screen(), [3, 1]);
        rows.go_to(0);
        assert_eq!(rows.on_screen(), [1, 0]);
        rows.set_rows_on_screen(9);
        assert_eq!(rows.on_screen(), [3, 1, 0]);
    }
}
