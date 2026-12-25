/// Which of a view's items the list shows, and in what order.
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

    pub(crate) fn clear(&mut self) {
        self.order.clear();
        self.matches.clear();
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
}
