//! One open view as the user sees it: which of its rows show, where the cursor
//! is, and the filter, search, and keys in effect. It goes on as it is while
//! another is on screen.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use crossterm::event::KeyEvent;

use crate::commands::{self, RowCommand, RowCommands, merge, spawn_details};
use crate::config::DetailsLoad;
use crate::expr::Reports;
use crate::item::Item;
use crate::keymap::{Action, CommandConfig, Key, Refresh, RunOn};
use crate::rows::Rows;
use crate::search::SearchDirection;
use crate::ui;
use crate::view::{Cells, FilterMatcher, Invalidation, Sought, UpdateOutcome, View};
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
    /// which waits until the list is on screen, as sorting a long list as it
    /// arrives would slow the one being looked at, and until the view is no
    /// longer `waiting`.
    unplaced: Vec<usize>,
    /// Showing only the selected items, when toggled on.
    selected_only: Option<SelectedOnly>,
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
    /// Mistakes in the view's expressions, found while preparing rows and the
    /// title.
    reports: Reports,
    matcher: FilterMatcher,
}

/// What showing the selected items only puts in place of the list while it is
/// on.
struct SelectedOnly {
    /// The rows shown, in order: the selected items as they were when this
    /// started, and any unselected there since.
    items: Vec<Item>,
    /// Where each of those items is, by ID.
    positions: HashMap<String, usize>,
    /// The cursor among them.
    rows: Rows,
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
            selected_only: None,
            search: String::new(),
            direction: SearchDirection::Forward,
            search_start: None,
            keymap,
            widths: RefCell::default(),
            reports: Reports::default(),
            matcher: FilterMatcher::default(),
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
        let screen = left.active_rows();
        self.rows.fit_as(screen);
        if let Some(only) = &mut self.selected_only {
            only.rows.fit_as(screen);
        }
        if self.view.status_tx.is_none() {
            self.load();
        } else {
            self.catch_up();
        }
    }

    /// Take over the actions still running and the selection of the list this
    /// one replaces.
    pub(crate) fn take_over_actions(&mut self, mut old: List) {
        self.view.selected = std::mem::take(&mut old.view.selected);
        self.view.take_over_actions(old.view);
    }

    // ── listing ──

    /// Run the list command. Anything already listed stays, with the cursor,
    /// until the new list takes its place, which it does at its first row where
    /// the rows were listed for other vars.
    pub(crate) fn load(&mut self) {
        self.view.reload_on_return = false;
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
    /// is looking for a row to put the cursor on, or else a few screens past
    /// the cursor. It goes by whole screens, so that not every step reads.
    fn want_rows(&mut self) {
        // Moving the cursor gives up on a row to put it on, or to go back to.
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

    /// How many rows down the cursor is, for a lazy list to read around. Places
    /// among rows listed for other vars say nothing about the ones to come, so
    /// then it's the top.
    fn depth(&self) -> usize {
        if self.view.outdated() {
            return 0;
        }
        self.rows.cursor_row().unwrap_or_default()
    }

    /// Whether the rows are held back, to be placed all at once. Rows placed as
    /// they come would be pushed down by better ones, and scores that come last
    /// would reorder them all, so a view that is sorted or filtered waits for
    /// the list and the scores. Rows already placed are never held back, and in
    /// the printed order they are only added at the end, so those show as they
    /// come.
    fn waiting(&self) -> bool {
        let view = &self.view;
        self.rows.is_blank()
            && (view.is_reading() || view.scoring.is_some())
            && (view.sorts_rows() || view.ranking_filter().is_some())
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

    /// Stop the loading the status bar reports, and give up on a row to put
    /// the cursor on. Rows that were held back show what has come, without the
    /// scores if those are still to come.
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
    /// they were listed for other vars, or are only part of a list. Showing
    /// selected items only shows the copies kept of them, which are all of them.
    pub(crate) fn rows_unsure(&self) -> Option<&'static str> {
        if self.showing_selected() {
            return None;
        }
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
        let row = self.rows.cursor_row().unwrap_or_default();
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
        self.sync_selected_only();
        self.unplaced.extend(changed);
        // A list may name the same item over and over, which mustn't pile up
        // while it goes unplaced.
        if self.unplaced.len() > 2 * self.view.items.len() {
            self.unplaced.sort_unstable();
            self.unplaced.dedup();
        }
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
            self.apply_cursor();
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
    /// come, put the cursor on the row it is to go to, and run the list command
    /// again if an action asked for that.
    pub(crate) fn catch_up(&mut self) {
        if !self.waiting() {
            self.place_unplaced();
        }
        // Even with no rows to place, as clearing a filter may show the row.
        self.apply_cursor();
        if self.view.reload_on_return {
            self.load();
        }
        // A list that has ended has no more to find the row in, unless its rows
        // are still held back. One about to run again may yet.
        if !self.view.listing && !self.waiting() {
            self.view.sought = None;
        }
    }

    /// Place the rows that have come, waited for or not.
    pub(crate) fn place_unplaced(&mut self) {
        if self.unplaced.is_empty() {
            return;
        }
        let mut items = std::mem::take(&mut self.unplaced);
        items.sort_unstable();
        items.dedup();
        self.place_rows(&items);
        self.follow_rows(None);
    }

    /// Hold back again rows that were placed before anything was on screen, if
    /// they are still to be waited for.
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
    pub(crate) fn place_cursor(&mut self, id: String) {
        self.view.sought = Some(Sought { id, read: true });
        self.apply_cursor();
        // Only a move from now on gives up on a row still to come. One made
        // before, in a view that was on screen already, doesn't.
        if self.view.sought.is_some() && self.view.listing {
            self.rows.go_to_top();
        }
    }

    /// Put the cursor on the row it's to be put on, as soon as the list has it.
    /// Where the cursor has been moved since it stays.
    fn apply_cursor(&mut self) {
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

    /// Whether only the selected items are being shown.
    pub(crate) fn showing_selected(&self) -> bool {
        self.selected_only.is_some()
    }

    /// The cursor and rows in effect: those of the selected-only view or the
    /// list's own.
    fn active_rows(&self) -> &Rows {
        match &self.selected_only {
            Some(only) => &only.rows,
            None => &self.rows,
        }
    }

    fn active_rows_mut(&mut self) -> &mut Rows {
        match &mut self.selected_only {
            Some(only) => &mut only.rows,
            None => &mut self.rows,
        }
    }

    /// The item a row index names in what is shown now.
    pub(crate) fn item_at(&self, index: usize) -> Option<&Item> {
        if let Some(only) = &self.selected_only {
            only.items.get(index)
        } else {
            self.view.items.get(index)
        }
    }

    /// Where an item is among the rows shown now, by ID.
    fn position_of(&self, id: &str) -> Option<usize> {
        if let Some(only) = &self.selected_only {
            let index = *only.positions.get(id)?;
            only.rows.position(index)
        } else {
            let index = self.view.index_of(id)?;
            self.rows.position(index)
        }
    }

    /// Keep the copies shown for selected-only in step with the listed or
    /// selected copies of the same items.
    fn sync_selected_only(&mut self) {
        let Some(only) = &mut self.selected_only else {
            return;
        };
        for item in &mut only.items {
            let source = self.view.selected.get(&item.id).or_else(|| {
                self.view
                    .index_of(&item.id)
                    .map(|index| &self.view.items[index])
            });
            if let Some(source) = source
                && source.revision() != item.revision()
            {
                *item = source.clone();
            }
        }
    }

    /// Work out from scratch which rows to show, for a new filter, sort, or list.
    pub(crate) fn recompute_cache(&mut self) {
        // Asked first, as rows that are showing must not be held back.
        let waiting = self.waiting();
        self.rows.clear();
        self.unplaced.clear();
        // The rows are about to change, so what was widest may not be.
        self.widths.get_mut().clear();
        let all: Vec<usize> = (0..self.view.items.len()).collect();
        if waiting {
            self.unplaced = all;
        } else {
            self.place_rows(&all);
        }
    }

    /// Put these items, which are new or have changed, where they belong among
    /// the rows shown, if the filter leaves them there.
    pub(crate) fn place_rows(&mut self, items: &[usize]) {
        let view = &self.view;
        let stayed = self.rows.place(
            items,
            self.matcher.scores(view),
            |index| view.sort_key(index),
            |a, b| view.compare(a.as_ref(), b.as_ref()),
        );
        if !stayed {
            self.widths.get_mut().clear();
        }
    }

    /// The items matching the current filter, best matches first and otherwise
    /// in the view's sort order, or the selected items in the order selected
    /// while showing only them.
    pub(crate) fn filtered_indices(&self) -> &[usize] {
        self.active_rows().indices()
    }

    /// The list index of the current item.
    pub(crate) fn list_selected(&self) -> usize {
        self.active_rows().cursor()
    }

    /// The row the cursor is on, if its item is among those shown.
    pub(crate) fn current_row(&self) -> Option<usize> {
        self.active_rows().cursor_row()
    }

    /// The item under the cursor, if it is one of those shown.
    pub(crate) fn current_item(&self) -> Option<&Item> {
        let index = self.active_rows().current()?;
        self.item_at(index)
    }

    /// The items of the rows on screen, by index.
    pub(crate) fn window(&self) -> &[usize] {
        self.active_rows().on_screen()
    }

    /// Say how many rows fit, as the list does while it draws.
    pub(crate) fn set_rows_on_screen(&self, rows: usize) {
        self.rows.set_rows_on_screen(rows);
        if let Some(only) = &self.selected_only {
            only.rows.set_rows_on_screen(rows);
        }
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

    /// What the title bar calls the view.
    pub(crate) fn title(&self) -> String {
        self.view.title(&self.reports)
    }

    /// The mistakes found in the view's expressions and not yet told.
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
        self.active_rows_mut().step(delta);
    }

    /// Go to the top, and follow the top row again.
    pub(crate) fn go_to_top(&mut self) {
        if self.showing_selected() {
            self.active_rows_mut().go_to_top();
        } else {
            self.view.sought = None;
            self.rows.go_to_top();
        }
    }

    /// Put the cursor on the last row loaded. Going there asks for more, so a
    /// list that was stopped goes on being read, and rows that are partial or
    /// outdated with no command to go on from, as after a dropped new list, are
    /// listed again.
    pub(crate) fn jump_bottom(&mut self) {
        if self.showing_selected() {
            if let Some(&last) = self.active_rows().indices().last() {
                self.active_rows_mut().go_to(last);
            }
            return;
        }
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
        self.active_rows_mut().put_on_row(0);
    }

    /// The cursor's row was used where it is, so the cursor stays with it.
    pub(crate) fn hold(&mut self) {
        self.active_rows_mut().hold();
    }

    // ── filter ──

    /// The filter in effect.
    pub(crate) fn filter_text(&self) -> &str {
        self.view.filter()
    }

    /// Have a filter in effect from the start, before anything is listed.
    pub(crate) fn start_with_filter(&mut self, text: &str) {
        self.view.set_filter(text);
    }

    /// Put a filter in effect. Where the list command filters, that's a new
    /// list.
    fn set_filter(&mut self, text: &str) {
        self.relist_with(|view| view.set_filter(text));
        // Where Portal does the filtering, that listed nothing again, and it's
        // for the rows to be matched anew.
        if self.view.filter_var().is_none() {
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

    /// Leave showing selected items only, or clear the search and the filter.
    pub(crate) fn clear(&mut self) {
        if self.showing_selected() {
            self.leave_selected_only();
            return;
        }
        let filtered = !self.filter_text().is_empty();
        if !filtered && self.search.is_empty() {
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

    // ── vars ──

    /// Set some of the view's vars, which lists it again if that changes any.
    pub(crate) fn set_vars(&mut self, values: Vec<(String, String)>) {
        self.relist_with(|view| view.set_vars(values));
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
        let from = origin.unwrap_or_else(|| self.rows.cursor());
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
        let Some(item) = self.current_item().cloned() else {
            return;
        };
        self.view.anchor = Some(item.id.clone());
        self.view.selected.toggle(&item);
        self.active_rows_mut().hold();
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
            .and_then(|id| self.position_of(id))
            .unwrap_or(to);
        let picked: Vec<Item> = match &self.selected_only {
            Some(only) => only.rows.indices()[from.min(to)..=from.max(to)]
                .iter()
                .filter_map(|&index| only.items.get(index).cloned())
                .collect(),
            None => self.rows.indices()[from.min(to)..=from.max(to)]
                .iter()
                .filter_map(|&index| self.view.items.get(index).cloned())
                .collect(),
        };
        for item in &picked {
            self.view.selected.select(item);
        }
        self.active_rows_mut().hold();
    }

    /// Unselect everything.
    pub(crate) fn clear_selection(&mut self) {
        self.view.selected.clear();
        self.view.anchor = None;
    }

    /// Show only the selected items, in the order selected, or stop showing
    /// only them and keep the filter, search, and list's own cursor.
    pub(crate) fn toggle_show_selected(&mut self) {
        if self.showing_selected() {
            self.leave_selected_only();
            return;
        }
        let items: Vec<Item> = self.view.selected.items().cloned().collect();
        let positions = items
            .iter()
            .enumerate()
            .map(|(index, item)| (item.id.clone(), index))
            .collect();
        let mut rows = Rows::default();
        rows.fit_as(&self.rows);
        if !items.is_empty() {
            let all: Vec<usize> = (0..items.len()).collect();
            rows.place(&all, |_| Some(0), |index| index, |a, b| a.cmp(b));
            rows.go_to_top();
        }
        self.selected_only = Some(SelectedOnly {
            items,
            positions,
            rows,
        });
    }

    /// Leave showing selected items only, keeping the list's own rows and
    /// cursor as they are.
    pub(crate) fn leave_selected_only(&mut self) {
        self.selected_only = None;
    }

    /// How many selected items aren't shown now: the filter hides them, a new
    /// list hasn't come to them yet, or they are gone.
    pub(crate) fn hidden_selected(&self) -> usize {
        if let Some(only) = &self.selected_only {
            return self
                .view
                .selected
                .items()
                .filter(|item| !only.positions.contains_key(&item.id))
                .count();
        }
        self.view
            .selected
            .items()
            .filter(|item| self.shown_row(Some(&item.id)).is_none())
            .count()
    }

    // ── actions ──

    /// The items an action would run on now, as copies in order. Selected items
    /// come in the order selected, whether or not they are shown; matching
    /// items in the order shown, and while showing selected items only, only
    /// those rows still selected.
    pub(crate) fn targets(&self, run_on: RunOn) -> Vec<Item> {
        match run_on {
            RunOn::Current => self.current_item().cloned().into_iter().collect(),
            RunOn::Matching => self.matching_items(),
            RunOn::SelectedOrCurrent if self.view.selected.is_empty() => {
                self.current_item().cloned().into_iter().collect()
            }
            RunOn::Selected | RunOn::SelectedOrCurrent => {
                self.view.selected.items().cloned().collect()
            }
        }
    }

    /// Whether any row is among the matching items now, without making copies
    /// of them all.
    pub(crate) fn has_matching(&self) -> bool {
        if let Some(only) = &self.selected_only {
            return only.rows.indices().iter().any(|&index| {
                only.items
                    .get(index)
                    .is_some_and(|item| self.view.selected.contains(&item.id))
            });
        }
        !self.rows.indices().is_empty()
    }

    fn matching_items(&self) -> Vec<Item> {
        if let Some(only) = &self.selected_only {
            return only
                .rows
                .indices()
                .iter()
                .filter_map(|&index| only.items.get(index))
                .filter(|item| self.view.selected.contains(&item.id))
                .cloned()
                .collect();
        }
        self.rows
            .indices()
            .iter()
            .filter_map(|&index| self.view.items.get(index).cloned())
            .collect()
    }

    /// An action is about to run on these items. A cursor whose item is one of
    /// them stays with it, but an action on all that match is about no row in
    /// particular.
    pub(crate) fn acting_on(&mut self, run_on: RunOn, targets: &[Item]) {
        if run_on == RunOn::Matching {
            return;
        }
        let current = self.current_item().map(|item| item.id.clone());
        if current.is_some_and(|id| targets.iter().any(|item| item.id == id)) {
            self.active_rows_mut().hold();
        }
    }

    /// Unselect the items whose commands were worked out, when an action that
    /// says `unselect` starts. Items with no command stay selected.
    pub(crate) fn unselect(&mut self, rows: &[RowCommand]) {
        for (target, _) in rows {
            self.view.selected.remove(&target.id);
        }
    }

    /// An action's command for each of these items. An item with no command is
    /// left out, and what couldn't be worked out counts as a failure.
    pub(crate) fn row_commands(&mut self, action: &CommandConfig, items: &[Item]) -> RowCommands {
        let made = commands::row_commands(&self.view, action, items);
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
    pub(crate) fn refresh_after(&mut self, refresh: Refresh, ids: &[String]) {
        if ids.is_empty() {
            return;
        }
        match refresh {
            Refresh::List => self.load(),
            Refresh::Details => {
                let indices: Vec<usize> =
                    ids.iter().filter_map(|id| self.view.index_of(id)).collect();
                self.view.ask_for_details(indices);
            }
            Refresh::None => {}
        }
    }

    /// Make stale what an action changed, if it was in this view or one this
    /// view extends: the rows to run again, or the whole list, which `catch_up`
    /// then does.
    pub(crate) fn invalidate(&mut self, invalidation: &Invalidation) {
        let config = &self.view.config;
        if config.name != invalidation.view && !config.based_on.contains(&invalidation.view) {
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

    /// End a run of commands if nothing is left of it. While the rows are being
    /// loaded there may be, as they can need commands of their own.
    pub(crate) fn settle_operations(&mut self) {
        if !self.loading() {
            self.view.settle_operations();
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

    /// The listed items the view's load setting asks for, most urgent first.
    fn wanted_details(&self) -> Vec<usize> {
        let active: Vec<usize> = self
            .active_rows()
            .on_screen()
            .iter()
            .filter_map(|&index| self.item_at(index))
            .filter_map(|item| self.view.index_of(&item.id))
            .collect();
        match self.view.config.details_load() {
            // A manual view differs only in which rows are marked stale.
            DetailsLoad::Visible | DetailsLoad::Manual => active,
            DetailsLoad::All => {
                let mut indices = active;
                indices.extend(0..self.view.items.len());
                indices
            }
        }
    }

    /// Refresh the details of the item under the cursor. Without details there
    /// is nothing to refresh, so this does nothing.
    pub(crate) fn refresh_current(&mut self) {
        let index = self
            .current_item()
            .and_then(|item| self.view.index_of(&item.id));
        self.view.ask_for_details(index);
    }

    /// Refresh details of the filtered items, or of all items when no filter is
    /// on, without listing again. Without details there is nothing to refresh,
    /// so this does nothing. Returns what to say where a filter narrowed it.
    pub(crate) fn refresh(&mut self) -> Option<String> {
        self.view.config.details.as_ref()?;
        let matching: Vec<usize> = self
            .active_rows()
            .indices()
            .iter()
            .filter_map(|&index| self.item_at(index))
            .filter_map(|item| self.view.index_of(&item.id))
            .collect();
        let count = self.active_rows().indices().len();
        self.view.ask_for_details(matching);
        if self.showing_selected() || self.filter_text().is_empty() {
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

    pub(crate) fn unplaced(&self) -> &[usize] {
        &self.unplaced
    }

    pub(crate) fn rows_mut(&mut self) -> &mut Rows {
        &mut self.rows
    }

    pub(crate) fn keymap_mut(&mut self) -> &mut HashMap<Key, Action> {
        &mut self.keymap
    }

    /// Put a filter in effect, leaving the rows for the caller to work out.
    pub(crate) fn set_filter_text(&mut self, text: &str) {
        self.view.set_filter(text);
    }

    pub(crate) fn set_search_text(&mut self, text: &str) {
        self.search = text.into();
    }
}
