//! One open view as the user sees it: which of its rows show, where the cursor
//! is, and the filter, search, and keys in effect. It goes on as it is while
//! another is on screen.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use crossterm::event::KeyEvent;
use nucleo_matcher::Matcher as FuzzyMatcher;
use nucleo_matcher::pattern::{Atom, AtomKind, CaseMatching, Normalization};

use crate::commands::{self, RowCommand, RowCommands, merge, spawn_details};
use crate::config::DetailsLoad;
use crate::expr::Reports;
use crate::item::Item;
use crate::keymap::{Action, CommandConfig, Key, Refresh, RunOn};
use crate::rows::Rows;
use crate::search::SearchDirection;
use crate::ui;
use crate::view::{Cells, Invalidation, Sought, UpdateOutcome, View};
use crate::workers;

/// Why an action on the matching rows didn't run.
pub(crate) const ROWS_OUTDATED: &str = "Rows outdated, nothing ran";
pub(crate) const ROWS_PARTIAL: &str = "List not complete, nothing ran";

/// How many screens past the cursor's a lazy list is read.
const SCREENS_AHEAD: usize = 3;

/// An open view. Its filter, rows, and cursor are only changed together, here.
pub(crate) struct List {
    view: View,
    /// The items to show, in order, and the cursor among them.
    rows: Rows,
    /// Items that are new or changed and have yet to be placed among the rows,
    /// which waits until the list is on screen. Sorting a long list as it
    /// arrives would slow the one being looked at.
    unplaced: Vec<usize>,
    /// Where items are placed while the view is `waiting`, out of sight. They
    /// are placed as they come, since placing a long list all at once would
    /// hold up the keys.
    staged: Rows,
    /// The filter in effect, where Portal does the filtering.
    filter: String,
    /// Whether there was a filter when the list command was last started, so
    /// that the rows are waited for. One typed later must not hide rows that
    /// may be showing by then.
    started_filtered: bool,
    /// The committed or being-previewed incremental search query.
    search: String,
    /// Which way that search runs, for repeating it.
    direction: SearchDirection,
    /// What the search being typed started from.
    search_start: Option<SearchStart>,
    /// The keys in effect: the view's own and the global ones.
    keymap: HashMap<Key, Action>,
    /// How wide each column's content has been, at the widest, since the rows
    /// last changed.
    widths: RefCell<Vec<usize>>,
    /// Mistakes in element expressions, found while preparing rows.
    reports: Reports,
    fuzzy_matcher: FuzzyMatcher,
    fuzzy_buf: Vec<char>,
}

/// How things were when a search prompt opened: where the search looks from,
/// and what cancelling it goes back to.
struct SearchStart {
    query: String,
    direction: SearchDirection,
    /// The ID of the row the cursor was on, which a new list may move.
    origin: Option<String>,
    /// Whether the cursor was staying with that row.
    held: bool,
}

/// Where the cursor was when a new list dropped its row.
struct Lost {
    id: Option<String>,
    row: usize,
    /// Whether the old rows were listed for other vars than those in effect.
    outdated: bool,
}

/// What matters of a list's updates wherever it is, on screen or off.
#[derive(Default)]
pub(crate) struct News {
    /// Whether its commands sent anything at all.
    pub received: bool,
    /// The list command ended in failure.
    pub list_failed: bool,
    /// What went wrong: the name of the item, view, or action, and the message.
    pub errors: Vec<(String, String)>,
    /// What actions made stale in other views.
    pub invalidations: Vec<Invalidation>,
}

impl News {
    pub(crate) fn add(&mut self, more: News) {
        self.received |= more.received;
        self.list_failed |= more.list_failed;
        self.errors.extend(more.errors);
        self.invalidations.extend(more.invalidations);
    }
}

/// What looking for a match of the search came to, and so what's to be said.
#[derive(Debug, PartialEq)]
pub(crate) enum Look {
    /// There's nothing to say: there was nothing to look for, or nothing in a
    /// whole list matches.
    Nothing,
    /// The cursor is on a match, so what was said of an earlier look no longer
    /// holds.
    Found,
    /// No row loaded matches and there may be more, so this says how far it
    /// looked.
    Missed(String),
}

impl List {
    pub(crate) fn new(view: View, keymap: HashMap<Key, Action>) -> Self {
        Self {
            view,
            rows: Rows::default(),
            unplaced: Vec::new(),
            staged: Rows::default(),
            filter: String::new(),
            started_filtered: false,
            search: String::new(),
            direction: SearchDirection::Forward,
            search_start: None,
            keymap,
            widths: RefCell::default(),
            reports: Reports::default(),
            fuzzy_matcher: FuzzyMatcher::new(nucleo_matcher::Config::DEFAULT.match_paths()),
            fuzzy_buf: Vec::new(),
        }
    }

    /// The view, to read. What changes it goes through the list, which keeps the
    /// rows and cursor in step.
    pub(crate) fn view(&self) -> &View {
        &self.view
    }

    // ── keys ──

    /// The keys in effect.
    pub(crate) fn keymap(&self) -> &HashMap<Key, Action> {
        &self.keymap
    }

    /// What a key is bound to. A shifted key with no binding of its own acts as
    /// the unshifted one.
    pub(crate) fn action_for(&self, key: KeyEvent) -> Option<Action> {
        let key = Key::from(key);
        let unshifted = Key {
            shift: false,
            ..key
        };
        self.keymap
            .get(&key)
            .or_else(|| self.keymap.get(&unshifted))
            .cloned()
    }

    // ── going on screen ──

    /// Go on screen in place of `left`, which stays as it is. A view not yet
    /// listed is listed now.
    pub(crate) fn show_in_place_of(&mut self, left: &List) {
        // How many rows fit is for the screen to say, until this one is drawn.
        self.rows.fit_as(&left.rows);
        if self.view.status_tx.is_none() {
            self.load();
        } else {
            self.catch_up();
        }
    }

    /// Take over the actions still running in the list this one replaces.
    pub(crate) fn take_over_actions(&mut self, old: List) {
        self.view.take_over_actions(old.view);
    }

    // ── listing ──

    /// Run the list command. Anything already listed stays, with the cursor,
    /// until the new list takes its place, which it does at its first row where
    /// the rows were listed for other vars.
    pub(crate) fn load(&mut self) {
        self.view.reload_on_return = false;
        self.started_filtered = !self.filter.is_empty();
        self.view.start_listing();
        if self.view.items.is_empty() {
            self.rows.forget_cursor();
        }
        self.recompute_cache();
        if !self.rows.is_held() {
            self.rows.go_to_top();
        }
        self.read_on();
    }

    /// Read as far as the cursor, and what has been found, now say to.
    pub(crate) fn read_on(&mut self) {
        self.want_rows();
        self.view.read_on();
    }

    /// Work out how many rows are wanted: all of them if the view isn't lazy or
    /// is looking for a row to select, or else a few screens past the cursor.
    /// It goes by whole screens, so that not every step reads.
    fn want_rows(&mut self) {
        // Moving the cursor gives up on a row to select, or to go back to.
        if self.rows.is_held() {
            self.view.sought = None;
        }
        let read_for = self.view.sought.as_ref().is_some_and(|sought| sought.read);
        self.view.wanted = if !self.view.is_lazy() || read_for {
            usize::MAX
        } else {
            let screen = self.rows.screenful();
            (self.depth() / screen + 1 + SCREENS_AHEAD) * screen
        };
    }

    /// How many rows down the cursor is, or in a reload the furthest down of it
    /// and the selected rows. Places among rows listed for other vars say
    /// nothing about the ones to come, so then it's the top.
    fn depth(&self) -> usize {
        let view = &self.view;
        if view.outdated() {
            return 0;
        }
        // Only rows that stay on screen through a reload have an old place.
        let selected = view.is_relisting().then_some(&view.marked);
        let places = selected.into_iter().flatten();
        places
            .filter_map(|id| view.index_of(id))
            .fold(self.cursor_row(), usize::max)
    }

    /// Whether the rows are held back, to be placed all at once. Rows placed as
    /// they come would be pushed down by better ones, and scores that come last
    /// would reorder them all, so a view with none placed that is sorted or
    /// filtered waits for the list and the scores. In the printed order rows
    /// are only added at the end, so they show as they come.
    fn waiting(&self) -> bool {
        let view = &self.view;
        let ranked_by_filter =
            self.started_filtered && !self.filter.is_empty() && view.filter_var().is_none();
        self.rows.is_blank()
            && (view.is_reading() || view.scoring.is_some())
            && (view.sorts_rows() || ranked_by_filter)
    }

    /// Whether the user is waiting for rows: the first screen of them, a new
    /// list, or all of them. Reading ahead of the cursor isn't worth a word.
    /// While they are, `clear` stops the loading.
    pub(crate) fn loading(&self) -> bool {
        let view = &self.view;
        let waited_for = view.wanted == usize::MAX
            || view.is_relisting()
            || view.loaded() < self.rows.screenful();
        self.waiting() || view.is_reading() && waited_for
    }

    /// Stop the loading the status bar reports, and give up on a row to select.
    /// Rows that were held back show what has come, without the scores if those
    /// are still to come.
    pub(crate) fn stop_loading(&mut self) {
        self.view.sought.take_if(|sought| sought.read);
        let waiting = self.waiting();
        self.view.stop_loading();
        if waiting {
            self.view.cancel_scoring();
            // Nothing else may be coming to have them placed.
            self.catch_up();
        }
    }

    /// Why the rows shown can't be taken for all that match, if they can't:
    /// they were listed for other vars, or are only part of a list.
    pub(crate) fn rows_unsure(&self) -> Option<&'static str> {
        if self.view.outdated() {
            Some(ROWS_OUTDATED)
        } else if !self.view.whole {
            Some(ROWS_PARTIAL)
        } else {
            None
        }
    }

    // ── updates ──

    /// Take in what the view's commands have sent, without waiting, keeping the
    /// cursor where it belongs. This is the same on screen and off, but for the
    /// rows left for `catch_up` to place.
    pub(crate) fn take_updates(&mut self) -> News {
        // Where the cursor is, in case a reload reorders or drops rows.
        let item = self.view.items.get(self.rows.cursor());
        let cursor_id = item.map(|item| item.id.clone());
        let row = self.cursor_row();
        let outdated = self.view.outdated();
        // A key since may have changed how many rows are enough.
        self.want_rows();

        let UpdateOutcome {
            received,
            changed,
            reorder,
            rows_replaced,
            list_failed,
            reload,
            errors,
            invalidations,
        } = self.view.take_updates();
        self.unplaced.extend(changed);
        // A new list or order can't wait, as the cursor goes by where its row
        // was before.
        if rows_replaced || reorder {
            let kept = cursor_id.as_deref().and_then(|id| self.view.index_of(id));
            if rows_replaced && let Some(index) = kept {
                self.rows.put(index);
            }
            self.recompute_cache();
            let gone = rows_replaced && kept.is_none();
            self.follow_rows(gone.then_some(Lost {
                id: cursor_id,
                row,
                outdated,
            }));
            self.apply_select();
        }
        self.view.reload_on_return |= reload;
        News {
            received,
            list_failed,
            errors,
            invalidations,
        }
    }

    /// Do what waits for the list to be on screen: place the rows that have
    /// come, go to a row that's to be selected, and run the list command again
    /// if an action asked for that.
    pub(crate) fn catch_up(&mut self) {
        if !self.waiting() {
            self.show_staged();
        }
        self.place_unplaced();
        // Even with no rows to place, as clearing a filter may show the row.
        self.apply_select();
        if self.view.reload_on_return {
            self.load();
        }
        // A list that has ended has no more to find the row in, unless its rows
        // are still held back. One about to run again may yet.
        if !self.view.listing && !self.waiting() {
            self.view.sought = None;
        }
    }

    /// Place the rows that have come, among those shown or out of sight.
    fn place_unplaced(&mut self) {
        if self.unplaced.is_empty() {
            return;
        }
        let mut items = std::mem::take(&mut self.unplaced);
        items.sort_unstable();
        items.dedup();
        self.place_rows(&items);
        self.follow_rows(None);
    }

    /// Show the rows placed out of sight, if there are any.
    fn show_staged(&mut self) {
        if !self.staged.is_blank() {
            self.rows.take_placed(&mut self.staged);
            self.follow_rows(None);
        }
    }

    /// Place and show the rows that have come, waited for or not.
    pub(crate) fn place_held(&mut self) {
        self.place_unplaced();
        self.show_staged();
    }

    /// Undo `place_held`, for rows that were placed before anything was on
    /// screen and are yet to be waited for.
    pub(crate) fn hold_back(&mut self) {
        self.rows.clear();
        self.recompute_cache();
    }

    /// Put the cursor where it belongs now that the rows have changed. `lost`
    /// says where it was, if a new list no longer has its row.
    fn follow_rows(&mut self, lost: Option<Lost>) {
        match lost {
            _ if !self.rows.is_held() => self.rows.go_to_top(),
            // Its place among rows listed for other vars means nothing here,
            // though the row itself may yet be listed.
            Some(lost) if lost.outdated => {
                self.view.sought = lost.id.map(|id| Sought { id, read: false });
                self.rows.go_to_top();
            }
            // Stay at the same place in the list.
            Some(lost) => self.rows.put_on_row(lost.row),
            None => self.rows.keep_shown(),
        }
    }

    /// Have the cursor go to this row, reading the list until it turns up.
    pub(crate) fn select(&mut self, id: String) {
        self.view.sought = Some(Sought { id, read: true });
    }

    /// Put the cursor on the row it's to be put on, as soon as the list has it.
    /// Where the cursor has been moved since it stays.
    fn apply_select(&mut self) {
        let Some(sought) = &self.view.sought else {
            return;
        };
        if let Some(index) = self.view.index_of(&sought.id)
            && self.rows.contains(index)
        {
            // A search opened before the row was listed returns to it.
            if let Some(start) = &mut self.search_start {
                start.origin = Some(sought.id.clone());
                start.held = true;
            }
            self.rows.go_to(index);
            self.view.sought = None;
        }
    }

    // ── rows ──

    /// Work out from scratch which rows to show, for a new filter, sort, or list.
    pub(crate) fn recompute_cache(&mut self) {
        // Asked first, as rows that are showing must not be held back.
        let waiting = self.waiting();
        self.rows.clear();
        self.staged.clear();
        self.unplaced.clear();
        // The rows are about to change, so what was widest may not be.
        self.widths.get_mut().clear();
        let all: Vec<usize> = (0..self.view.items.len()).collect();
        if waiting {
            self.unplaced = all;
        } else {
            self.place_among(&all, false);
        }
    }

    /// Put these items, which are new or have changed, where they belong among
    /// the rows, if the filter leaves them there. While the view is `waiting`
    /// those are not the rows shown.
    pub(crate) fn place_rows(&mut self, items: &[usize]) {
        self.place_among(items, self.waiting());
    }

    /// `place_rows`, for a caller that knows which rows they go among.
    fn place_among(&mut self, items: &[usize], staged: bool) {
        let rows = match staged {
            true => &mut self.staged,
            false => &mut self.rows,
        };
        let view = &self.view;
        // Where the list command filters, every row it listed matches.
        let filter = Some(self.filter.as_str())
            .filter(|filter| !filter.is_empty() && view.filter_var().is_none())
            .map(|filter| {
                Atom::new(
                    filter,
                    CaseMatching::Ignore,
                    Normalization::Smart,
                    AtomKind::Fuzzy,
                    false, // multi-word
                )
            });
        let (matcher, buffer) = (&mut self.fuzzy_matcher, &mut self.fuzzy_buf);
        let score = |index: usize| match &filter {
            Some(filter) => view.match_score(&view.items[index], filter, matcher, buffer),
            // All the same, so the view's sort decides the whole order.
            None => Some(0),
        };
        let stayed = rows.place(
            items,
            score,
            |index| view.sort_key(index),
            |a, b| view.compare(a, b),
        );
        if !stayed {
            self.widths.get_mut().clear();
        }
    }

    /// The items matching the current filter, best matches first and otherwise
    /// in the view's sort order.
    pub(crate) fn filtered_indices(&self) -> &[usize] {
        self.rows.indices()
    }

    /// The list index of the current item.
    pub(crate) fn list_selected(&self) -> usize {
        self.rows.cursor()
    }

    /// The row the cursor is on, if its item is among those shown.
    pub(crate) fn current_row(&self) -> Option<usize> {
        self.rows.cursor_row()
    }

    /// Which of the rows shown the cursor is on.
    fn cursor_row(&self) -> usize {
        self.current_row().unwrap_or_default()
    }

    /// The item under the cursor, if it is one of those shown.
    pub(crate) fn current_item(&self) -> Option<&Item> {
        self.view.items.get(self.rows.current()?)
    }

    /// The items of the rows on screen, by index.
    pub(crate) fn window(&self) -> &[usize] {
        self.rows.on_screen()
    }

    /// Say how many rows fit, as the list does while it draws.
    pub(crate) fn set_rows_on_screen(&self, rows: usize) {
        self.rows.set_rows_on_screen(rows);
    }

    /// The list index of the row with this ID, if it's one of those shown.
    fn shown_row(&self, id: Option<&str>) -> Option<usize> {
        let index = self.view.index_of(id?)?;
        self.rows.contains(index).then_some(index)
    }

    /// What each of an item's elements shows, noting what goes wrong.
    pub(crate) fn cells(&self, item: &Item) -> Cells {
        self.view.cells(item, &self.reports)
    }

    /// The mistakes found in element expressions and not yet told.
    pub(crate) fn take_reports(&self) -> Vec<String> {
        self.reports.take()
    }

    /// The widest each column's content has been, counting these widths.
    pub(crate) fn widest_content(&self, now: Vec<usize>) -> Vec<usize> {
        let mut seen = self.widths.borrow_mut();
        seen.resize(now.len(), 0);
        for (seen, now) in seen.iter_mut().zip(now) {
            *seen = (*seen).max(now);
        }
        seen.clone()
    }

    // ── moving ──

    /// Move up or down, as far as there are rows.
    pub(crate) fn step(&mut self, delta: isize) {
        self.rows.step(delta);
    }

    /// Go to the top, and follow the top row again.
    pub(crate) fn go_to_top(&mut self) {
        self.view.sought = None;
        self.rows.go_to_top();
    }

    /// Put the cursor on the last row loaded. Going there asks for more, so a
    /// list that was stopped goes on being read, and rows that are partial or
    /// outdated with no command to go on from, as after a dropped new list, are
    /// listed again.
    pub(crate) fn jump_bottom(&mut self) {
        self.view.stopped = false;
        if let Some(&last) = self.rows.indices().last() {
            self.rows.go_to(last);
        }
        if self.rows_unsure().is_some() && !self.view.listing && !self.view.list_failed {
            self.load();
        }
    }

    /// Put the cursor on the top row, without that holding it there.
    pub(crate) fn put_on_first_row(&mut self) {
        self.rows.put_on_row(0);
    }

    /// The cursor's row was used where it is, so the cursor stays with it.
    pub(crate) fn hold(&mut self) {
        self.rows.hold();
    }

    // ── filter ──

    /// The filter in effect.
    pub(crate) fn filter_text(&self) -> &str {
        self.view.filter_value().unwrap_or(&self.filter)
    }

    /// Have a filter in effect from the start, before anything is listed.
    pub(crate) fn start_with_filter(&mut self, text: String) {
        self.view.set_filter(&text);
        self.filter = text;
    }

    /// Put a filter in effect. Where the list command filters, that's a new
    /// list.
    fn set_filter(&mut self, text: &str) {
        self.filter = text.to_string();
        if self.view.filter_var().is_some() {
            self.relist_with(|view| view.set_filter(text));
        } else {
            self.recompute_cache();
        }
    }

    /// Apply a filter, keeping the cursor's row if it still matches.
    pub(crate) fn apply_filter(&mut self, text: &str) {
        self.set_filter(text);
        if self.rows.current().is_none() {
            self.rows.go_to_top();
        }
    }

    pub(crate) fn clear_filter(&mut self) {
        let had_filter = !self.filter_text().is_empty();
        self.set_filter("");
        if had_filter && self.rows.current().is_some() {
            self.rows.hold();
        } else {
            self.rows.keep_shown();
        }
    }

    /// Clear the search and the filter, or with neither, the selection, which
    /// goes only once there is nothing else to clear.
    pub(crate) fn clear(&mut self) {
        let filtered = !self.filter_text().is_empty();
        if !filtered && self.search.is_empty() {
            self.view.marked.clear();
            self.view.anchor = None;
            return;
        }
        self.clear_search();
        if filtered {
            self.clear_filter();
        }
    }

    // ── sort ──

    /// Put a sort in effect, or none. Choosing the sort already in effect does
    /// nothing, so its score command doesn't run again.
    pub(crate) fn apply_sort(&mut self, sort: Option<usize>) {
        if self.view.active_sort == sort {
            return;
        }
        // A sort that sets vars, or the one left behind, lists again.
        self.relist_with(|view| view.active_sort = sort);
        // Listing again has started the score command, if the sort has one.
        self.view.score_active_sort();
        self.recompute_cache();
        if self.rows.is_held() {
            self.rows.keep_shown();
        } else {
            self.rows.go_to_top();
        }
    }

    /// Make a change to the view and, if that changed any var's value, list it
    /// again. That cancels the listing in progress, along with its processes and
    /// whatever it has sent that hasn't been read.
    fn relist_with(&mut self, change: impl FnOnce(&mut View)) {
        let before = self.view.env();
        change(&mut self.view);
        if self.view.env() != before {
            self.load();
        }
    }

    // ── search ──

    /// The active incremental search query, empty when there is none.
    pub(crate) fn search_text(&self) -> &str {
        &self.search
    }

    /// Which way the search runs.
    pub(crate) fn search_direction(&self) -> SearchDirection {
        self.direction
    }

    /// Look for something else from here on, until it's finished or cancelled.
    pub(crate) fn start_search(&mut self, direction: SearchDirection) {
        self.search_start = Some(SearchStart {
            query: self.search.clone(),
            direction: self.direction,
            origin: self.current_item().map(|item| item.id.clone()),
            held: self.rows.is_held(),
        });
        self.direction = direction;
    }

    /// Show where a search being typed leads, without narrowing the list.
    /// Returns whether it leads to a match.
    pub(crate) fn preview_search(&mut self, text: String) -> bool {
        self.search = text;
        let Some(start) = &self.search_start else {
            return false;
        };
        let (origin, held) = (self.shown_row(start.origin.as_deref()), start.held);
        let from = origin.unwrap_or(self.rows.cursor());
        let found = self.find_search_match(from, true, self.direction);
        match found {
            Some(found) => self.rows.go_to(found),
            None => self.return_to(origin, held),
        }
        found.is_some()
    }

    /// Settle on a search. Rows may have come since the last key, and only now
    /// is it time to say that there is no match.
    pub(crate) fn finish_search(&mut self, text: String) -> Look {
        let look = if text.is_empty() {
            self.search = text;
            Look::Nothing
        } else if self.preview_search(text) {
            Look::Found
        } else {
            self.missed(self.direction)
        };
        self.search_start = None;
        look
    }

    /// Go back to how things were before the search being typed.
    pub(crate) fn cancel_search(&mut self) {
        let Some(start) = self.search_start.take() else {
            return;
        };
        self.search = start.query;
        self.direction = start.direction;
        let origin = self.shown_row(start.origin.as_deref());
        self.return_to(origin, start.held);
    }

    pub(crate) fn clear_search(&mut self) {
        self.search.clear();
        self.direction = SearchDirection::Forward;
    }

    /// Move to the next match of the active search, the way it runs or the
    /// other.
    pub(crate) fn step_search(&mut self, reverse: bool) -> Look {
        let direction = match reverse {
            false => self.direction,
            true => self.direction.opposite(),
        };
        if self.search.is_empty() {
            return Look::Nothing;
        }
        match self.find_search_match(self.rows.cursor(), false, direction) {
            Some(found) => {
                self.rows.go_to(found);
                Look::Found
            }
            None => self.missed(direction),
        }
    }

    /// What to say of a search that found nothing. The rows may be only part of
    /// a list, so say how many it had to look in. In a whole list it has been
    /// around them all, and there is nothing to add.
    fn missed(&self, direction: SearchDirection) -> Look {
        if self.view.whole && !self.waiting() {
            return Look::Nothing;
        }
        let side = match direction {
            SearchDirection::Forward => "below",
            SearchDirection::Backward => "above",
        };
        let count = self.rows.indices().len();
        let rows = if count == 1 { "row" } else { "rows" };
        Look::Missed(format!("No match {side} in {count} loaded {rows}"))
    }

    /// Put the cursor back where a search started. If that row has gone, or
    /// there was none, a cursor that was held stays where it is, on a row that
    /// shows.
    fn return_to(&mut self, origin: Option<usize>, held: bool) {
        match origin {
            Some(index) => self.rows.restore(index, held),
            // A cursor that wasn't held belongs at the top, as when no row had
            // been listed to start from.
            None if !held => self.rows.go_to_top(),
            None => self.rows.keep_shown(),
        }
    }

    /// The first of the rows shown that matches the active search, looking from
    /// the item `from`, or from an end of the list if that isn't shown. It goes
    /// around the end only where the rows are a whole list.
    pub(crate) fn find_search_match(
        &self,
        from: usize,
        including: bool,
        direction: SearchDirection,
    ) -> Option<usize> {
        let indices = self.rows.indices();
        if self.search.is_empty() {
            return None;
        }
        let from = self.rows.position(from);
        // The rows from the start of the look on, and those before it.
        let (ahead, behind) = match direction {
            SearchDirection::Forward => {
                let start = from.map_or(0, |row| row + usize::from(!including));
                let (behind, ahead) = indices.split_at(start);
                (ahead, behind)
            }
            SearchDirection::Backward => {
                let end = from.map_or(indices.len(), |row| row + usize::from(including));
                indices.split_at(end)
            }
        };
        let behind = if self.view.whole { behind } else { &[] };
        let matches = |&index: &&usize| {
            let cells = self.cells(&self.view.items[*index]);
            ui::item_matches_search(&self.view.config.table.columns, &cells, &self.search)
        };
        let found = match direction {
            SearchDirection::Forward => ahead.iter().chain(behind).find(matches),
            SearchDirection::Backward => behind.iter().chain(ahead).rfind(matches),
        };
        found.copied()
    }

    // ── selection ──

    /// Select the current row, or unselect it, without moving.
    pub(crate) fn toggle_select(&mut self) {
        let Some(id) = self.current_item().map(|item| item.id.clone()) else {
            return;
        };
        if !self.view.marked.remove(&id) {
            self.view.marked.insert(id.clone());
        }
        self.view.anchor = Some(id);
        self.rows.hold();
    }

    /// Select the rows shown from the last one toggled to the cursor, or only
    /// the current one when that row isn't shown.
    pub(crate) fn select_range(&mut self) {
        let Some(to) = self.current_row() else {
            return;
        };
        let from = self
            .view
            .anchor
            .as_deref()
            .and_then(|id| self.view.index_of(id))
            .and_then(|anchor| self.rows.position(anchor))
            .unwrap_or(to);
        for &index in &self.rows.indices()[from.min(to)..=from.max(to)] {
            self.view.marked.insert(self.view.items[index].id.clone());
        }
        self.rows.hold();
    }

    /// How many selected rows aren't shown: the filter hides them, or a new list
    /// hasn't come to them yet.
    pub(crate) fn hidden_selected(&self) -> usize {
        let marked = self.view.marked.iter();
        marked
            .filter(|&id| self.shown_row(Some(id)).is_none())
            .count()
    }

    // ── actions ──

    /// The rows an action would run on now, in the order shown. There are none
    /// when rows are selected and the filter hides them all.
    pub(crate) fn targets(&self, run_on: RunOn) -> Vec<usize> {
        match run_on {
            RunOn::Matching => self.rows.indices().to_vec(),
            RunOn::Selected if !self.view.marked.is_empty() => self
                .rows
                .indices()
                .iter()
                .copied()
                .filter(|&index| self.view.marked.contains(&self.view.items[index].id))
                .collect(),
            RunOn::Current | RunOn::Selected => self
                .current_item()
                .map(|_| self.rows.cursor())
                .into_iter()
                .collect(),
        }
    }

    /// The item a question about these rows is about: the current one if it is
    /// among them, or else the first.
    pub(crate) fn item_asked_about(&self, targets: &[usize]) -> Option<&Item> {
        let cursor = self.rows.cursor();
        let about = if targets.contains(&cursor) {
            Some(cursor)
        } else {
            targets.first().copied()
        };
        self.view.items.get(about?)
    }

    /// An action is about to run on these rows. A cursor whose row is one of
    /// them stays with it, but an action on all that match is about no row in
    /// particular.
    pub(crate) fn acting_on(&mut self, run_on: RunOn, targets: &[usize]) {
        if run_on != RunOn::Matching && targets.contains(&self.rows.cursor()) {
            self.rows.hold();
        }
    }

    /// An action's command for each of these rows. A row with none is left out,
    /// and what couldn't be worked out counts as a failure.
    pub(crate) fn row_commands(
        &mut self,
        action: &CommandConfig,
        indices: &[usize],
    ) -> RowCommands {
        let made = commands::row_commands(&self.view, action, indices);
        if !made.errors.is_empty() {
            self.view.operation_failed();
        }
        made
    }

    /// Run a background action's commands, which report to this view.
    pub(crate) fn run_in_background(&mut self, action: &CommandConfig, rows: Vec<RowCommand>) {
        let mut invalidation = None;
        let targets: Vec<workers::ActionTarget> = rows
            .into_iter()
            .map(|(target, more)| {
                invalidation = merge(invalidation.take(), more);
                target
            })
            .collect();
        if action.refresh == Refresh::List {
            let ids = targets.iter().map(|target| target.id.clone());
            self.view.acted_on.extend(ids);
        }
        for target in &targets {
            *self
                .view
                .actions_running
                .entry(target.id.clone())
                .or_default() += 1;
            self.view.operation_started();
        }
        workers::spawn_action_workers(
            targets,
            self.view.action_tx.clone(),
            action.refresh == Refresh::Details,
            action.refresh == Refresh::List,
            invalidation,
            action.background_limit.turns(),
        );
    }

    /// Refresh what a foreground action on these rows says it changed.
    pub(crate) fn refresh_after(&mut self, refresh: Refresh, ids: Vec<String>) {
        if ids.is_empty() {
            return;
        }
        match refresh {
            Refresh::List => {
                self.view.acted_on.extend(ids);
                self.load();
            }
            Refresh::Details => {
                let indices: Vec<usize> =
                    ids.iter().filter_map(|id| self.view.index_of(id)).collect();
                self.view.ask_for_details(indices);
            }
            Refresh::None => {}
        }
    }

    /// Make stale what an action changed, if it was in this view: the rows to
    /// run again, or the whole list, which `catch_up` then does.
    pub(crate) fn invalidate(&mut self, invalidation: &Invalidation) {
        if self.view.config.name != invalidation.view {
            return;
        }
        match &invalidation.items {
            None => self.view.reload_on_return = true,
            Some(ids) => {
                let indices: Vec<usize> =
                    ids.iter().filter_map(|id| self.view.index_of(id)).collect();
                self.view.mark_outdated(indices);
            }
        }
    }

    /// End a run of commands if nothing is left of it.
    pub(crate) fn settle_operations(&mut self) {
        self.view.settle_operations();
    }

    /// A notice of rows lost has its time from when it can be seen.
    pub(crate) fn see_lost_selected(&mut self) {
        if let Some((_, since @ None)) = &mut self.view.lost_selected {
            *since = Some(std::time::Instant::now());
        }
    }

    // ── details ──

    /// Start details commands for the rows the view wants that are out of date,
    /// a few at a time. Returns what couldn't be started, or nothing where there
    /// was none to start.
    pub(crate) fn start_details(&mut self) -> Option<Vec<(String, String)>> {
        // While rows are being waited for, those on screen may yet change.
        if self.view.config.details.is_none() || self.view.stale.is_empty() || self.loading() {
            return None;
        }
        let free = workers::DETAILS_CONCURRENCY.saturating_sub(self.view.details_running.len());
        let mut chosen = HashSet::new();
        let wanted: Vec<usize> = self
            .wanted_details()
            .into_iter()
            .filter(|&index| {
                let id = &self.view.items[index].id;
                self.view.stale.contains(id)
                    && !self.view.details_running.contains(id)
                    && chosen.insert(index)
            })
            .take(free)
            .collect();
        if wanted.is_empty() {
            return None;
        }
        Some(spawn_details(&mut self.view, wanted))
    }

    /// The items the view's load setting asks for, most urgent first.
    fn wanted_details(&self) -> Vec<usize> {
        match self.view.config.details_load() {
            // A manual view differs only in which rows are marked stale.
            DetailsLoad::Visible | DetailsLoad::Manual => self.rows.on_screen().to_vec(),
            DetailsLoad::All => {
                let mut indices = self.rows.on_screen().to_vec();
                indices.extend(0..self.view.items.len());
                indices
            }
        }
    }

    /// Refresh the details of the item under the cursor. Without details there
    /// is nothing to refresh, so this does nothing.
    pub(crate) fn refresh_current(&mut self) {
        self.view.ask_for_details(self.rows.current());
    }

    /// Refresh details of the filtered items, or of all items when no filter is
    /// on, without listing again. Without details there is nothing to refresh,
    /// so this does nothing. Returns what to say where a filter narrowed it.
    pub(crate) fn refresh(&mut self) -> Option<String> {
        self.view.config.details.as_ref()?;
        let matching = self.rows.indices().to_vec();
        let count = matching.len();
        self.view.ask_for_details(matching);
        if self.filter_text().is_empty() {
            return None;
        }
        let matching = match self.rows_unsure() {
            Some(_) => "",
            None => " matching",
        };
        Some(format!("Refreshing {count}{matching}, list not reloaded"))
    }
}

/// What tests reach past the list's own methods for, to set things up.
#[cfg(test)]
impl List {
    pub(crate) fn view_mut(&mut self) -> &mut View {
        &mut self.view
    }

    pub(crate) fn rows(&self) -> &Rows {
        &self.rows
    }

    pub(crate) fn rows_mut(&mut self) -> &mut Rows {
        &mut self.rows
    }

    pub(crate) fn keymap_mut(&mut self) -> &mut HashMap<Key, Action> {
        &mut self.keymap
    }

    /// Put a filter in effect, leaving the rows for the caller to work out.
    pub(crate) fn set_filter_text(&mut self, text: &str) {
        self.filter = text.into();
    }

    pub(crate) fn set_search_text(&mut self, text: &str) {
        self.search = text.into();
    }
}
