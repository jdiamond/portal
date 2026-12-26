//! A named presentation backed by a view-local list command and item store.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use nucleo_matcher::pattern::{Atom, AtomKind, CaseMatching, Normalization};
use nucleo_matcher::{Matcher, Utf32Str};
use serde_json::{Map, Value};
use tokio::io::BufReader;
use tokio::process::ChildStdout;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::watch;
use tokio::task::AbortHandle;

use crate::config::{DetailsLoad, ListFormat, SortBy, ViewConfig, set_var};
use crate::expr::{Element, Rendered, Reports, Row, Scope};
use crate::item::Item;
use crate::process::{self, Running};
use crate::sort::{self, SortKey};
use crate::updates::{self, UpdateSender, WakeSignal};

/// The fewest rows the list command may be read ahead of the main loop, which
/// has the screen and the keys to see to between one batch and the next.
const BATCH: usize = 4096;

/// Something a view's background work reports.
#[derive(Debug, Clone)]
pub enum StatusUpdate {
    /// An item (or field patch) from the list command.
    ListItem { item: Item },
    /// The list command exited; an error is present on failure.
    ListFinished { error: Option<String> },
    /// A details command finished, with any fields it reported.
    DetailsFinished {
        id: String,
        result: Result<Option<Item>, String>,
    },
    /// An action finished. Its name is carried along, since the item may no
    /// longer be listed.
    ActionFinished {
        id: String,
        name: String,
        error: Option<String>,
        /// The action changed the item, so its details are out of date.
        refresh_details: bool,
        /// The last of the action's items to finish, and the action changed the
        /// list, so the list command is to be run again.
        reload: bool,
        /// The last of the action's items to finish, and the action changed
        /// something in another view.
        invalidates: Option<Box<Invalidation>>,
    },
    /// A sort's score command finished.
    Scores {
        sort: usize,
        result: Result<HashMap<String, f64>, String>,
    },
}

/// Items in the order listed, found by ID.
#[derive(Default)]
struct Listing {
    items: Vec<Item>,
    indices: HashMap<String, usize>,
}

impl Listing {
    fn upsert(&mut self, item: Item) -> usize {
        upsert(&mut self.items, &mut self.indices, item)
    }
}

/// What an action made stale in another view of its file, worked out when it
/// started, since the item it ran on may not be listed when it ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invalidation {
    pub view: String,
    /// The IDs of the rows, or all of them.
    pub items: Option<Vec<String>>,
}

/// What a view's commands sent since it was last asked, beyond what the view
/// keeps of it itself.
#[derive(Default)]
pub(crate) struct UpdateOutcome {
    /// Whether they sent anything at all.
    pub received: bool,
    /// The items that are new or changed, by index.
    pub changed: Vec<usize>,
    /// Scores came, so the order may have changed.
    pub reorder: bool,
    /// A new list took the rows' place, so they are to be worked out again.
    pub rows_replaced: bool,
    /// The list command ended in failure.
    pub list_failed: bool,
    /// An action asks for the list command to run again.
    pub reload: bool,
    /// What went wrong: the name of the item, view, or action, and the message.
    pub errors: Vec<(String, String)>,
    /// What actions made stale in other views, and of which file.
    pub invalidations: Vec<Invalidation>,
}

/// A row the cursor is to be put on.
pub(crate) struct Sought {
    pub id: String,
    /// Whether the list is read until it turns up. It is for a row asked for
    /// by whatever opened the view, and not for one the cursor was on.
    pub read: bool,
}

/// What an item's elements show: for each column, for each of its elements.
pub(crate) type Cells = Arc<Vec<Vec<Rendered>>>;

/// A title as worked out.
struct Titled {
    /// What stood in for the vars then, which is all it goes by, so it's out of
    /// date once that differs.
    args: Vec<(String, String)>,
    text: String,
}

/// A view, and the values it was opened with for some of its vars:
/// what history keeps, and what tells one instance of a view from another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Location {
    pub view: String,
    /// Sorted by var name.
    pub args: Vec<(String, String)>,
}

pub struct View {
    /// The values it was opened with, which stand in for its vars' defaults.
    pub(crate) args: Vec<(String, String)>,
    /// What actions have set since, over `args`.
    set: Vec<(String, String)>,
    /// The row to put the cursor on once the list has it. Dropped when the
    /// list has ended.
    pub(crate) sought: Option<Sought>,
    /// An action changed what it lists, its own or another view's, so the list
    /// command is to run again once it's on screen, which is at once for the one
    /// that is.
    pub(crate) reload_on_return: bool,
    /// The IDs of the rows the user has selected. All of them are listed, but
    /// for any a new list hasn't come to yet.
    pub(crate) marked: HashSet<String>,
    /// The ID of the row toggled last, where a range selection starts.
    pub(crate) anchor: Option<String>,
    /// The IDs of rows that an action which lists again was run on: their going
    /// is its own doing.
    pub(crate) acted_on: HashSet<String>,
    /// How many selected rows a new list dropped, still to be told, and when
    /// that was first on screen.
    pub(crate) lost_selected: Option<(usize, Option<Instant>)>,
    /// The view as its file defines it.
    pub config: Arc<ViewConfig>,
    /// The environment the view's commands get as it was opened, before what
    /// the sort and the filter in effect set.
    vars: Vec<(String, String)>,
    /// The filter in effect. It starts as what the filter var holds, where the
    /// list command does the filtering.
    filter: String,
    /// Which of the view's sorts is in effect.
    pub(crate) active_sort: Option<usize>,
    /// What each sort's command last reported, by item ID.
    pub(crate) scores: HashMap<usize, HashMap<String, f64>>,
    /// Sorts whose scores are from the current load.
    scored: HashSet<usize>,
    /// The score command running, which is only ever the sort in effect's.
    pub(crate) scoring: Option<(usize, AbortHandle)>,
    /// Items whose details are out of date, or were never fetched.
    pub(crate) stale: HashSet<String>,
    /// Items whose details were asked for in a manual view, which are the ones
    /// it keeps up to date. Other views keep all of theirs, and record nothing.
    asked: HashSet<String>,
    pub items: Vec<Item>,
    item_indices: HashMap<String, usize>,
    /// What each item's elements showed, by item ID, with the revision of the
    /// item it was worked out from. Out of date once the item has changed.
    cell_cache: RefCell<HashMap<String, (u64, Cells)>>,
    /// The title last worked out, if any has been.
    title_cache: RefCell<Option<Titled>>,
    /// What the current load's details and score commands report on. Replacing
    /// it cancels them.
    pub(crate) status_tx: Option<UpdateSender>,
    status_rx: Option<UnboundedReceiver<StatusUpdate>>,
    /// What the list command reports on, apart from the rest so that it can be
    /// dropped alone, which cancels it.
    pub(crate) list_rx: Option<UnboundedReceiver<StatusUpdate>>,
    /// What wakes the main loop, which every view of an app shares.
    wake_signal: WakeSignal,
    /// What actions report on, which lasts as long as the view.
    pub(crate) action_tx: UpdateSender,
    action_rx: UnboundedReceiver<StatusUpdate>,
    /// Items with a details command running.
    pub(crate) details_running: HashSet<String>,
    /// Running actions per item ID.
    pub(crate) actions_running: HashMap<String, usize>,
    /// A new list, held until it takes the place of the rows on screen.
    incoming: Option<Listing>,
    /// Rows a new list took the place of that it has yet to list, for what is
    /// known about them. Empty once a list has ended.
    replaced: HashMap<String, Item>,
    /// The environment the list command was given for the rows in `items`.
    rows_env: Vec<(String, String)>,
    /// Whether those are all the rows it lists, having ended without failing.
    pub(crate) whole: bool,
    /// The list command is running, or waiting to be read.
    pub(crate) listing: bool,
    /// The last listing ended in failure, and none has started since.
    pub(crate) list_failed: bool,
    /// How many rows are wanted of the list, which is read no further.
    pub(crate) wanted: usize,
    /// The user stopped the loading, so nothing more is read until they ask
    /// for it.
    pub(crate) stopped: bool,
    /// How many items this listing has sent that have been taken in, and how
    /// many it may send.
    received: usize,
    allowed: watch::Sender<usize>,
    /// When the last run of commands finished, if all of it succeeded.
    pub(crate) operations_done_at: Option<Instant>,
    /// The run going on, from a command starting, or failing to, until none
    /// is running: whether any of it has failed.
    run_failed: Option<bool>,
}

/// How Portal matches items against a filter, for the list and `--list` alike.
/// The matcher is large, so it's kept from one filter to the next.
pub(crate) struct FilterMatcher {
    matcher: Matcher,
    buffer: Vec<char>,
}

impl Default for FilterMatcher {
    fn default() -> Self {
        Self {
            matcher: Matcher::new(nucleo_matcher::Config::DEFAULT.match_paths()),
            buffer: Vec::new(),
        }
    }
}

impl FilterMatcher {
    /// How well each of a view's items, by index, matches its filter, going by
    /// the item's best search field, or `None` where it doesn't. Where Portal
    /// has nothing to match, all match the same, which leaves their order to
    /// whoever asks.
    pub(crate) fn scores<'a>(
        &'a mut self,
        view: &'a View,
    ) -> impl FnMut(usize) -> Option<u16> + 'a {
        let pattern = view.ranking_filter().map(|filter| {
            Atom::new(
                filter,
                CaseMatching::Ignore,
                Normalization::Smart,
                AtomKind::Fuzzy,
                false, // multi-word
            )
        });
        move |index| {
            let Some(pattern) = &pattern else {
                return Some(0);
            };
            let item = &view.items[index];
            view.config
                .search_fields
                .iter()
                .filter_map(|field| item.search_text(field))
                .filter_map(|text| {
                    let text = Utf32Str::new(&text, &mut self.buffer);
                    pattern.score(text, &mut self.matcher)
                })
                .max()
        }
    }
}

async fn run_scores(command: &str, env: Vec<(String, String)>) -> Result<HashMap<String, f64>> {
    let (running, stdout) = Running::piped(process::shell(command, env, None))?;
    let mut reader = BufReader::new(stdout);
    let mut scores = HashMap::new();
    let mut line_number = 0;
    while let Some(line) = process::read_bounded_line(&mut reader, process::LINE_LIMIT)
        .await
        .context("reading score output")?
    {
        line_number += 1;
        sort::parse_score_line(&line, line_number, &mut scores)?;
    }
    running.finish().await?.check("command")?;
    Ok(scores)
}

/// Send each item the list command prints, for as many as are allowed. Returning
/// early kills the command.
async fn read_list(
    running: Running,
    stdout: ChildStdout,
    format: &ListFormat,
    mut allowed: watch::Receiver<usize>,
    tx: &UpdateSender,
) -> Result<()> {
    let mut reader = BufReader::new(stdout);
    let mut line_number = 0;
    let mut sent = 0;
    loop {
        // With nothing read, the pipe fills and the command waits.
        allowed.wait_for(|&allowed| sent < allowed).await?;
        let Some(line) = process::read_bounded_line(&mut reader, process::LINE_LIMIT)
            .await
            .context("reading list output")?
        else {
            break;
        };
        line_number += 1;
        let item = parse_line(&line, format)
            .with_context(|| format!("parsing list line {line_number}"))?;
        if let Some(item) = item {
            tx.send(StatusUpdate::ListItem { item })?;
            sent += 1;
        }
    }
    let finished = running.finish().await.context("waiting for list command")?;
    finished.check("list command")
}

/// Add an item, or merge a patch into the one with its ID. Returns where it is.
fn upsert(items: &mut Vec<Item>, indices: &mut HashMap<String, usize>, mut patch: Item) -> usize {
    if let Some(&index) = indices.get(&patch.id) {
        items[index].merge_fields_from(patch);
        return index;
    }
    if patch.field("name").is_none() {
        patch.set_value("name", Value::String(patch.id.clone()));
    }
    indices.insert(patch.id.clone(), items.len());
    items.push(patch);
    items.len() - 1
}

impl View {
    pub fn from_config(config: impl Into<Arc<ViewConfig>>) -> Self {
        Self::opened(config.into(), WakeSignal::default(), Vec::new())
    }

    /// A view opened with values for some of its vars, that wakes the main loop
    /// it's shown by when it has news.
    pub(crate) fn opened(
        config: Arc<ViewConfig>,
        wake_signal: WakeSignal,
        args: Vec<(String, String)>,
    ) -> Self {
        let vars = config
            .env_with(&args)
            .expect("vars are validated when loaded");
        let filter_var = config.list.filter_var.as_ref();
        let filter = vars.iter().find(|(var, _)| Some(var) == filter_var);
        let filter = filter.map(|(_, value)| value.clone()).unwrap_or_default();
        let active_sort = config
            .default_sort
            .as_ref()
            .and_then(|name| config.sorts.get_index_of(name));
        let (action_tx, action_rx) = updates::channel(&wake_signal);
        let mut view = Self {
            wake_signal,
            action_tx,
            action_rx,
            details_running: HashSet::new(),
            actions_running: HashMap::new(),
            incoming: None,
            replaced: HashMap::new(),
            // Until it is first listed, its rows are taken to be all of those
            // for its vars.
            rows_env: Vec::new(),
            whole: true,
            active_sort,
            scores: HashMap::new(),
            scored: HashSet::new(),
            scoring: None,
            vars,
            filter,
            args,
            set: Vec::new(),
            sought: None,
            reload_on_return: false,
            marked: HashSet::new(),
            anchor: None,
            acted_on: HashSet::new(),
            lost_selected: None,
            config,
            stale: HashSet::new(),
            asked: HashSet::new(),
            items: Vec::new(),
            item_indices: HashMap::new(),
            cell_cache: RefCell::default(),
            title_cache: RefCell::default(),
            status_tx: None,
            status_rx: None,
            list_rx: None,
            listing: false,
            list_failed: false,
            wanted: usize::MAX,
            stopped: false,
            received: 0,
            allowed: watch::Sender::new(0),
            operations_done_at: None,
            run_failed: None,
        };
        view.rows_env = view.env();
        view
    }

    /// Take over the actions still running in the view this one replaces, so
    /// that what they say, and what they refresh, is heard here.
    pub(crate) fn take_over_actions(&mut self, old: View) {
        if old.actions_running.is_empty() {
            return;
        }
        self.action_tx = old.action_tx;
        self.action_rx = old.action_rx;
        self.actions_running = old.actions_running;
        self.acted_on = old.acted_on;
        self.run_failed = old.run_failed;
    }

    /// The text that stands for an item outside the table, such as in shell
    /// completion. Typing it as a filter finds the item again.
    pub fn filter_word(&self, item: &Item) -> String {
        item.search_text(&self.config.search_fields[0])
            .unwrap_or_else(|| item.display_name().to_string())
    }

    /// The view's config, to try it with something else set.
    #[cfg(test)]
    pub(crate) fn config_mut(&mut self) -> &mut ViewConfig {
        Arc::make_mut(&mut self.config)
    }

    /// Which view this is, and what it was opened with.
    pub(crate) fn location(&self) -> Location {
        Location {
            view: self.config.name.clone(),
            args: self.args.clone(),
        }
    }

    /// The var the filter is written to, where the list command does the
    /// filtering.
    pub fn filter_var(&self) -> Option<&str> {
        self.config.list.filter_var.as_deref()
    }

    /// The filter in effect.
    pub(crate) fn filter(&self) -> &str {
        &self.filter
    }

    /// Put a filter in effect. Where the list command filters, it's told from
    /// the next command run on.
    pub(crate) fn set_filter(&mut self, text: &str) {
        text.clone_into(&mut self.filter);
    }

    /// What Portal itself matches the items against, if anything. Where the
    /// list command filters, every item it listed matches.
    pub(crate) fn ranking_filter(&self) -> Option<&str> {
        Some(self.filter()).filter(|filter| !filter.is_empty() && self.filter_var().is_none())
    }

    /// What the sort in effect goes by.
    fn active_sort_by(&self) -> Option<&SortBy> {
        Some(&self.config.sorts.get_index(self.active_sort?)?.1.by)
    }

    /// Set some of the vars. The one for the filter is the filter.
    pub(crate) fn set_vars(&mut self, values: Vec<(String, String)>) {
        for (name, value) in values {
            if self.filter_var() == Some(name.as_str()) {
                self.set_filter(&value);
            } else {
                set_var(&mut self.set, &name, &value);
            }
        }
    }

    /// What has been set since it was opened: the vars actions set, and the
    /// filter.
    fn changes(&self) -> impl Iterator<Item = (&str, &str)> {
        let set = self.set.iter();
        let filter = self.filter_var().map(|name| (name, self.filter()));
        set.map(|(name, value)| (name.as_str(), value.as_str()))
            .chain(filter)
    }

    /// The vars the sort in effect sets.
    fn sort_vars(&self) -> impl Iterator<Item = (&String, &String)> {
        let vars = self.active_sort_by().and_then(|by| match by {
            SortBy::Vars(vars) => Some(vars),
            _ => None,
        });
        vars.into_iter().flatten()
    }

    /// The environment for the view's commands: its vars as it was opened,
    /// with what has been set since, and what the sort in effect sets.
    pub(crate) fn env(&self) -> Vec<(String, String)> {
        let mut env = self.vars.clone();
        for (name, value) in self.changes() {
            set_var(&mut env, name, value);
        }
        for (name, value) in self.sort_vars() {
            set_var(&mut env, name, value);
        }
        env
    }

    /// What it was opened with, and what has been set since but by the sort.
    pub(crate) fn args_now(&self) -> Vec<(String, String)> {
        let mut args = self.args.clone();
        for (name, value) in self.changes() {
            set_var(&mut args, name, value);
        }
        args.sort();
        args
    }

    /// The values that stand in for the view's vars in an expression: what it
    /// was opened with, and what actions, the filter, and the sort have set
    /// since.
    pub(crate) fn current_args(&self) -> Vec<(String, String)> {
        let mut args = self.args_now();
        for (name, value) in self.sort_vars() {
            set_var(&mut args, name, value);
        }
        args
    }

    /// What an expression sees in this view, where `args` are its
    /// `current_args`.
    pub(crate) fn scope<'a>(
        &'a self,
        item: Option<&'a Item>,
        args: &'a [(String, String)],
    ) -> Scope<'a> {
        Scope {
            item,
            view: &self.config.name,
            vars: &self.config.vars,
            args,
        }
    }

    /// What the title bar calls the view: its `title` for the vars in effect,
    /// or its label where it has none, or where that fails, which is reported,
    /// or comes to nothing. It is asked for on every turn of the main loop, so
    /// it is only worked out again once the vars have changed.
    pub(crate) fn title(&self, reports: &Reports) -> String {
        let label = || self.config.display_label().to_string();
        let Some(title) = &self.config.title else {
            return label();
        };
        let args = self.current_args();
        let mut cache = self.title_cache.borrow_mut();
        if let Some(titled) = &*cache
            && titled.args == args
        {
            return titled.text.clone();
        }
        let text = match title.evaluate(&self.scope(None, &args)) {
            // As in a cell, a tab would take no room and join what it parts.
            Ok(text) => Some(text.replace('\t', " ")).filter(|text| !text.trim().is_empty()),
            Err(message) => {
                let path = format!("views.{}.title", self.config.name);
                reports.report(&path, &message);
                None
            }
        };
        let text = text.unwrap_or_else(label);
        *cache = Some(Titled {
            args,
            text: text.clone(),
        });
        text
    }

    /// Whether the rows were listed for other vars than those in effect.
    pub(crate) fn outdated(&self) -> bool {
        self.rows_env != self.env()
    }

    /// Whether Portal puts the rows in an order other than the one they're
    /// printed in.
    pub(crate) fn sorts_rows(&self) -> bool {
        self.active_sort
            .and_then(|sort| self.config.sorts.get_index(sort))
            .is_some_and(|(_, sort)| sort.is_local())
    }

    /// What a person sees the sort in effect called.
    pub fn sort_label(&self) -> Option<&str> {
        let (name, sort) = self.config.sorts.get_index(self.active_sort?)?;
        Some(sort.display_label(name))
    }

    /// What the sort in effect orders an item by.
    pub(crate) fn sort_key(&self, index: usize) -> Option<SortKey<'_>> {
        let scores = self.scores.get(&self.active_sort?);
        sort::key(self.active_sort_by()?, scores, &self.items[index])
    }

    /// Order two items under the sort in effect, if there is one.
    pub(crate) fn compare(&self, a: &Option<SortKey>, b: &Option<SortKey>) -> std::cmp::Ordering {
        match self.active_sort_by() {
            Some(by) => sort::compare(by, a, b),
            None => std::cmp::Ordering::Equal,
        }
    }

    /// Run the score command of the sort in effect, unless its scores are
    /// already current. Any other sort's command is cancelled.
    pub(crate) fn score_active_sort(&mut self) {
        if let Some((sort, _)) = &self.scoring {
            if Some(*sort) == self.active_sort {
                return;
            }
            self.cancel_scoring();
        }
        let Some(active) = self.active_sort else {
            return;
        };
        if self.scored.contains(&active) {
            return;
        }
        let (Some(SortBy::Score { command, .. }), Some(tx)) =
            (self.active_sort_by(), &self.status_tx)
        else {
            return;
        };
        let (command, env, tx) = (command.clone(), self.env(), tx.clone());
        let task = tokio::spawn(async move {
            let result = tokio::select! {
                _ = tx.closed() => return,
                result = run_scores(&command, env) => result,
            };
            let result = result.map_err(|error| format!("{error:#}"));
            let _ = tx.send(StatusUpdate::Scores {
                sort: active,
                result,
            });
        });
        self.scoring = Some((active, task.abort_handle()));
    }

    /// Forget which scores are current. They still order the list until the
    /// next run replaces them.
    pub(crate) fn expire_scores(&mut self) {
        self.cancel_scoring();
        self.scored.clear();
    }

    /// Stop the score command, if one is running. What it may have sent already
    /// is ignored.
    pub(crate) fn cancel_scoring(&mut self) {
        if let Some((_, task)) = self.scoring.take() {
            task.abort();
        }
    }

    /// The name of the sort whose score command is running.
    pub(crate) fn scoring_name(&self) -> Option<&str> {
        let (sort, _) = self.scoring.as_ref()?;
        let (name, _) = self.config.sorts.get_index(*sort)?;
        Some(name)
    }

    /// Start the list command. Nothing is read of it until that's allowed.
    fn start_list(&mut self, tx: UpdateSender) -> Result<()> {
        let command = process::shell(&self.config.list.command, self.env(), None);
        let (running, stdout) =
            Running::piped(command).context("starting the view list command")?;
        let format = self.config.list.format.clone();
        self.received = 0;
        self.allowed = watch::Sender::new(0);
        let allowed = self.allowed.subscribe();

        tokio::spawn(async move {
            // Once the view stops listening, dropping the reader kills the command.
            tokio::select! {
                _ = tx.closed() => {}
                result = read_list(running, stdout, &format, allowed, &tx) => {
                    let error = result.err().map(|error| format!("{error:#}"));
                    let _ = tx.send(StatusUpdate::ListFinished { error });
                }
            }
        });
        Ok(())
    }

    /// Run the list command to completion, for callers that need the whole list.
    pub async fn load_items(&mut self) -> Result<()> {
        let (tx, mut rx) = updates::channel(&self.wake_signal);
        self.start_list(tx)?;
        self.allowed.send_replace(usize::MAX);
        while let Some(update) = rx.recv().await {
            match update {
                StatusUpdate::ListItem { item } => {
                    self.upsert_item(item);
                }
                StatusUpdate::ListFinished { error: None } => return Ok(()),
                StatusUpdate::ListFinished { error: Some(error) } => bail!(error),
                _ => {}
            }
        }
        bail!("list command stopped before finishing")
    }

    /// Merge a list update into its item, or add it. Returns the item's index.
    pub fn upsert_item(&mut self, patch: Item) -> usize {
        upsert(&mut self.items, &mut self.item_indices, patch)
    }

    /// What each of the item's elements shows, for each column. They are worked
    /// out the first time they're asked for, and again only after the item has
    /// changed. Whatever goes wrong is noted in `reports`, once per expression.
    pub(crate) fn cells(&self, item: &Item, reports: &Reports) -> Cells {
        let mut cache = self.cell_cache.borrow_mut();
        if let Some((revision, cells)) = cache.get(&item.id)
            && *revision == item.revision()
        {
            return cells.clone();
        }
        let elements: Vec<&Element> = self
            .config
            .table
            .columns
            .iter()
            .flat_map(|column| &column.elements)
            .collect();
        let mut row = Row::new(item, &elements);
        let cells: Vec<Vec<Rendered>> = self
            .config
            .table
            .columns
            .iter()
            .map(|column| {
                column
                    .elements
                    .iter()
                    .map(|element| {
                        element.evaluate_in(&mut row, &mut |path, message| {
                            reports.report(path, message)
                        })
                    })
                    .collect()
            })
            .collect();
        let cells = Arc::new(cells);
        cache.insert(item.id.clone(), (item.revision(), cells.clone()));
        cells
    }

    /// How many items have their cells worked out.
    #[cfg(test)]
    pub(crate) fn cells_ready(&self) -> usize {
        self.cell_cache.borrow().len()
    }

    /// Drop every item's cells, so the next ask works them out again.
    #[cfg(test)]
    pub(crate) fn forget_cells(&self) {
        self.cell_cache.borrow_mut().clear();
    }

    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.item_indices.get(id).copied()
    }

    /// Whether the list command is read only as far as it's needed.
    pub(crate) fn is_lazy(&self) -> bool {
        self.config.list.lazy
    }

    /// How many rows the listing in progress has come to.
    pub(crate) fn loaded(&self) -> usize {
        match &self.incoming {
            Some(incoming) => incoming.items.len(),
            None => self.items.len(),
        }
    }

    /// Run the list command, stopping it if it's running already, along with
    /// the details commands of the last list. Actions carry on. A command that
    /// can't be started says so as one that failed does, with `ListFinished`.
    pub(crate) fn start_listing(&mut self) {
        self.details_running.clear();
        self.begin_listing();
        self.operations_done_at = None;
        // A run cut short has nothing to say, but a failure still counts
        // against what follows, as when the action that failed asked for this.
        if !self.is_busy() {
            self.run_failed.take_if(|failed| !*failed);
        }
        self.stopped = false;
        self.stale.clear();
        self.expire_scores();

        let (tx, rx) = updates::channel(&self.wake_signal);
        self.status_tx = Some(tx);
        self.status_rx = Some(rx);
        let (tx, rx) = updates::channel(&self.wake_signal);
        self.list_rx = Some(rx);
        match self.start_list(tx.clone()) {
            Ok(()) => self.score_active_sort(),
            Err(error) => {
                let error = Some(format!("{error:#}"));
                let _ = tx.send(StatusUpdate::ListFinished { error });
            }
        }
    }

    /// Prepare for the list command to run again. An empty view fills as items
    /// arrive; otherwise the rows stay until the new list takes their place.
    pub(crate) fn begin_listing(&mut self) {
        self.incoming = (!self.items.is_empty()).then(Listing::default);
        if self.incoming.is_none() {
            // The rows to come are for these vars.
            self.rows_env = self.env();
            self.whole = false;
        }
        self.listing = true;
        self.list_failed = false;
    }

    /// How many rows are still to be read before the list command is left to
    /// wait.
    fn missing(&self) -> usize {
        match self.stopped {
            true => 0,
            false => self.wanted.saturating_sub(self.loaded()),
        }
    }

    /// Whether the list is being read, and not waiting until more is wanted.
    pub(crate) fn is_reading(&self) -> bool {
        self.listing && self.missing() > 0
    }

    /// Whether it's a new list that is being read, with the old rows on screen.
    pub(crate) fn is_relisting(&self) -> bool {
        self.incoming.is_some()
    }

    /// Let the list command be read as far as the rows wanted, a batch at a
    /// time. What it has sent is no measure of the rows, since those with the
    /// same ID are one, so each time it is allowed as many more as are missing.
    /// The batches grow with the list, since what each costs does too.
    pub(crate) fn read_on(&self) {
        let batch = BATCH.max(self.loaded() / 64);
        let allowed = self.received + self.missing().min(batch);
        self.allowed.send_if_modified(|current| {
            let changed = *current != allowed;
            *current = allowed;
            changed
        });
    }

    /// Whether the list command can send nothing more until it's allowed to.
    #[cfg(test)]
    pub(crate) fn is_held_back(&self) -> bool {
        *self.allowed.borrow() <= self.received
    }

    /// Take an item from the list command. Returns its index if that changed
    /// the rows.
    pub(crate) fn list_item(&mut self, item: Item) -> Option<usize> {
        self.received += 1;
        if let Some(incoming) = &mut self.incoming {
            incoming.upsert(item);
            return None;
        }
        let item = self.recall(item);
        let index = self.upsert_item(item);
        self.mark_outdated([index]);
        Some(index)
    }

    /// An item as listed, with what the row it replaces had that it leaves out.
    fn recall(&mut self, item: Item) -> Item {
        match self.replaced.remove(&item.id) {
            Some(mut known) => {
                known.merge_fields_from(item);
                known
            }
            None => item,
        }
    }

    /// Whether a new list is to take the rows' place for having any row at
    /// all, since they were listed for other vars. A reload of current rows
    /// waits until there's enough of it.
    fn replaces_at_once(&self) -> bool {
        let started = self.incoming.as_ref().map(|new| !new.items.is_empty());
        started == Some(true) && self.outdated()
    }

    /// Put a new list in place of the rows once it's time, for the rest to be
    /// added to. Returns whether it did.
    fn swap_if_ready(&mut self) -> bool {
        let ready = self.is_relisting() && (!self.is_reading() || self.replaces_at_once());
        if ready {
            self.swap(false);
        }
        ready
    }

    /// The list command has ended. Swap in a new list, unless it's one that
    /// failed before it could take the rows' place, which leaves them alone.
    /// Returns whether the rows changed.
    pub(crate) fn finish_listing(&mut self, succeeded: bool) -> bool {
        self.listing = false;
        self.list_failed = !succeeded;
        let relisted = self.is_relisting() && (succeeded || self.replaces_at_once());
        if relisted {
            self.swap(succeeded);
        } else if succeeded {
            self.whole = true;
            self.settle_marks();
        } else if self.is_relisting() {
            self.keep_rows();
        }
        // Not `clear`, which would hold on to the room for every row.
        self.replaced = HashMap::new();
        self.asked.retain(|id| self.item_indices.contains_key(id));
        relisted
    }

    /// Give up on a new list and keep the rows there are, whose details were
    /// dropped when it started.
    fn keep_rows(&mut self) {
        self.incoming = None;
        self.mark_outdated(0..self.items.len());
    }

    /// Read no further until more is asked for. A new list that hasn't taken
    /// the rows' place is dropped, its command with it, and they stay as they
    /// were.
    pub(crate) fn stop_loading(&mut self) {
        if self.is_relisting() {
            self.listing = false;
            self.list_rx = None;
            self.keep_rows();
        } else {
            self.stopped = true;
        }
    }

    /// Put the new list, or as much as there is of it, in place of the rows,
    /// keeping what is already known about each item that is still listed.
    fn swap(&mut self, whole: bool) {
        let Some(incoming) = self.incoming.take() else {
            return;
        };
        let old = std::mem::take(&mut self.items);
        self.replaced
            .extend(old.into_iter().map(|item| (item.id.clone(), item)));
        let new = incoming.items.into_iter();
        self.items = new.map(|item| self.recall(item)).collect();
        self.item_indices = incoming.indices;
        // Rows listed for the same vars are read about as far again, so what
        // isn't among them by now is taken to be gone. A selected row deeper
        // than a lazy list had read when an action on it finished is too,
        // though it may yet come.
        let current = !self.outdated();
        self.rows_env = self.env();
        self.whole = whole;
        let (listed, replaced) = (&self.item_indices, &self.replaced);
        self.cell_cache
            .get_mut()
            .retain(|id, _| listed.contains_key(id));
        self.asked
            .retain(|id| listed.contains_key(id) || replaced.contains_key(id));
        self.mark_outdated(0..self.items.len());
        if whole || current {
            self.settle_marks();
        }
    }

    /// Unselect the rows that are no longer listed: those the whole list didn't
    /// have, and those taken to be gone by an action's doing. Any others may
    /// yet come.
    fn settle_marks(&mut self) {
        let (listed, acted_on) = (&self.item_indices, &self.acted_on);
        // A range selection starts nowhere once its row is known to be gone.
        if self.whole {
            self.anchor.take_if(|id| !listed.contains_key(id));
        }
        let mut lost = 0;
        self.marked.retain(|id| {
            let gone = !listed.contains_key(id) && (self.whole || acted_on.contains(id));
            lost += usize::from(gone && !acted_on.contains(id));
            !gone
        });
        if lost > 0 {
            // Added to what has yet to be seen.
            let unseen = match self.lost_selected {
                Some((count, None)) => count,
                _ => 0,
            };
            self.lost_selected = Some((unseen + lost, None));
        }
        // This list shows what finished actions did, so only a row still being
        // acted on may yet go by it.
        self.acted_on
            .retain(|id| self.actions_running.contains_key(id));
    }

    /// Take in everything the view's commands have sent, without waiting, and
    /// say what happened.
    pub(crate) fn take_updates(&mut self) -> UpdateOutcome {
        let mut outcome = UpdateOutcome::default();
        let mut stale = Vec::new();
        loop {
            let update = self
                .list_rx
                .as_mut()
                .and_then(|rx| rx.try_recv().ok())
                .or_else(|| self.status_rx.as_mut()?.try_recv().ok())
                .or_else(|| self.action_rx.try_recv().ok());
            let Some(update) = update else {
                break;
            };
            outcome.received = true;
            match update {
                StatusUpdate::Scores { sort, result } => {
                    // A run that was cancelled may have sent its scores first,
                    // and they mustn't reorder the rows now.
                    if self.scoring.take_if(|(run, _)| *run == sort).is_none() {
                        continue;
                    }
                    match result {
                        Ok(scores) => {
                            self.scores.insert(sort, scores);
                            self.scored.insert(sort);
                            outcome.reorder = true;
                        }
                        Err(message) => {
                            let name = self
                                .config
                                .sorts
                                .get_index(sort)
                                .map_or("", |(name, _)| name);
                            outcome.errors.push((
                                self.config.name.clone(),
                                format!("sort `{name}`: {message}"),
                            ));
                        }
                    }
                }
                StatusUpdate::DetailsFinished { id, result } => {
                    self.details_running.remove(&id);
                    let index = self.index_of(&id);
                    match result {
                        Ok(Some(patch)) => {
                            if let Some(index) = index {
                                self.items[index].merge_fields_from(patch);
                                outcome.changed.push(index);
                            }
                        }
                        Ok(None) => {}
                        Err(message) => {
                            self.operation_failed();
                            let name = index
                                .map(|index| self.items[index].display_name().to_string())
                                .unwrap_or_else(|| id.clone());
                            outcome.errors.push((name, message));
                        }
                    }
                }
                StatusUpdate::ActionFinished {
                    id,
                    name,
                    error,
                    refresh_details,
                    reload,
                    invalidates,
                } => {
                    outcome.reload |= reload;
                    if let Some(invalidation) = invalidates {
                        outcome.invalidations.push(*invalidation);
                    }
                    finish(&mut self.actions_running, &id);
                    if let Some(message) = error {
                        self.operation_failed();
                        outcome.errors.push((name, message));
                    }
                    if refresh_details {
                        stale.push(id);
                    }
                }
                StatusUpdate::ListItem { item } => {
                    outcome.changed.extend(self.list_item(item));
                }
                StatusUpdate::ListFinished { error } => {
                    outcome.rows_replaced |= self.finish_listing(error.is_none());
                    if let Some(error) = error {
                        outcome.errors.push((self.config.name.clone(), error));
                        outcome.list_failed = true;
                    }
                }
            }
        }
        outcome.rows_replaced |= self.swap_if_ready();
        self.ask_for_details_of(stale);
        outcome
    }

    /// Mark stale the details that were asked for, by a refresh or by an action
    /// on the rows. Their old values stay until replaced.
    pub(crate) fn ask_for_details(&mut self, indices: impl IntoIterator<Item = usize>) {
        self.mark_stale(indices, true);
    }

    /// Ask for the details of the rows an action changed, by ID, since a new
    /// list moves rows. One yet to be listed, as in a view opened afresh while
    /// the action ran, is remembered for when it is.
    fn ask_for_details_of(&mut self, ids: Vec<String>) {
        let mut listed = Vec::new();
        for id in ids {
            match self.index_of(&id) {
                Some(index) => listed.push(index),
                None if self.listing && self.config.details_load() == DetailsLoad::Manual => {
                    self.asked.insert(id);
                }
                None => {}
            }
        }
        self.ask_for_details(listed);
    }

    /// Mark stale what may have changed without anyone asking about it: rows
    /// listed again, or named by an action. In a manual view that's only those
    /// asked for before.
    pub(crate) fn mark_outdated(&mut self, indices: impl IntoIterator<Item = usize>) {
        self.mark_stale(indices, false);
    }

    fn mark_stale(&mut self, indices: impl IntoIterator<Item = usize>, asking: bool) {
        if self.config.details.is_none() {
            return;
        }
        let manual = self.config.details_load() == DetailsLoad::Manual;
        for index in indices {
            let Some(item) = self.items.get(index) else {
                continue;
            };
            if manual && asking {
                self.asked.insert(item.id.clone());
            } else if manual && !self.asked.contains(&item.id) {
                continue;
            }
            self.stale.insert(item.id.clone());
        }
    }

    /// Whether any command is running for the view's items.
    pub(crate) fn is_busy(&self) -> bool {
        !self.details_running.is_empty() || !self.actions_running.is_empty()
    }

    /// A command has been started for one of the view's items.
    pub(crate) fn operation_started(&mut self) {
        self.run_failed.get_or_insert(false);
        self.operations_done_at = None;
    }

    /// A command for one of the view's items failed, or couldn't be started.
    pub(crate) fn operation_failed(&mut self) {
        self.run_failed = Some(true);
        self.operations_done_at = None;
    }

    /// End the run if nothing is left running, which is done only if all of
    /// it succeeded.
    pub(crate) fn settle_operations(&mut self) {
        if !self.is_busy()
            && let Some(failed) = self.run_failed.take()
        {
            self.operations_done_at = (!failed).then(Instant::now);
        }
    }

    /// How many items have a command running.
    pub(crate) fn busy_items(&self) -> usize {
        let details = self.details_running.iter();
        let actions = self.actions_running.keys();
        details.chain(actions).collect::<HashSet<_>>().len()
    }
}

/// Drop one running command for an item.
fn finish(running: &mut HashMap<String, usize>, id: &str) {
    if let Some(count) = running.get_mut(id) {
        *count -= 1;
        if *count == 0 {
            running.remove(id);
        }
    }
}

/// Read a line the list command printed as an item. A blank one is none.
fn parse_line(line: &str, format: &ListFormat) -> Result<Option<Item>> {
    match format {
        ListFormat::Lines if line.is_empty() => Ok(None),
        ListFormat::Lines => Ok(Some(named_after_id(line))),
        ListFormat::Tsv { .. } if line.is_empty() => Ok(None),
        ListFormat::Tsv {
            fields,
            key,
            delimiter,
        } => parse_tsv(line, fields, *key, delimiter).map(Some),
        ListFormat::Jsonl { .. } if line.trim().is_empty() => Ok(None),
        ListFormat::Jsonl { key_field } => parse_json(line, key_field).map(Some),
    }
}

fn named_after_id(id: &str) -> Item {
    let mut item = Item::new(id);
    item.set_value("name", Value::String(id.to_string()));
    item
}

fn parse_tsv(line: &str, fields: &[String], key: usize, delimiter: &str) -> Result<Item> {
    let values: Vec<&str> = line.split(delimiter).collect();
    if values.len() > fields.len() {
        bail!(
            "it has {} values but only {} fields are declared",
            values.len(),
            fields.len()
        );
    }
    let id = values
        .get(key)
        .filter(|id| !id.is_empty())
        .with_context(|| format!("it has no `{}`, which is the item key", fields[key]))?;
    let mut item = named_after_id(id);
    for (index, field) in fields.iter().enumerate() {
        match values.get(index).filter(|value| !value.is_empty()) {
            Some(value) => item.set_value(field, Value::String(value.to_string())),
            None => item.set_empty(field),
        }
    }
    Ok(item)
}

fn parse_json(line: &str, key_field: &str) -> Result<Item> {
    let object: Map<String, Value> =
        serde_json::from_str(line).context("it is not a JSON object")?;
    let id = object
        .get(key_field)
        .and_then(json_identity)
        .with_context(|| format!("it has no usable `{key_field}`"))?;
    Ok(item_from_json(&id, object))
}

/// An item with an object's fields, where `null` is a value left empty.
fn item_from_json(id: &str, object: Map<String, Value>) -> Item {
    let mut item = Item::new(id);
    for (field, value) in object {
        match value {
            Value::Null => item.set_empty(field),
            value => item.set_value(field, value),
        }
    }
    item
}

/// Parse a details command's output into a field patch for the item `id`.
pub(crate) fn parse_details(id: &str, output: &str) -> Result<Option<Item>> {
    let output = output.trim();
    if output.is_empty() {
        return Ok(None);
    }
    let object = serde_json::from_str(output).context("details output must be one JSON object")?;
    Ok(Some(item_from_json(id, object)))
}

fn json_identity(value: &Value) -> Option<String> {
    match value {
        Value::String(value) if !value.is_empty() => Some(value.clone()),
        Value::Number(value) => Some(value.to_string()),
        Value::Bool(value) => Some(value.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::item::FieldValue;

    #[tokio::test]
    async fn command_view_turns_output_lines_into_items() {
        let config = Config::with_views(
            "",
            &[(
                "plain",
                r#"
[list]
command = "printf 'alpha\\nbeta\\n'"
[table]
show_header = false
"#,
            )],
        )
        .unwrap();
        let mut view = View::from_config(config.active_view());

        view.load_items().await.unwrap();

        assert_eq!(view.items.len(), 2);
        assert_eq!(view.items[0].id, "alpha");
        assert_eq!(view.items[0].text("name"), Some("alpha"));
        assert_eq!(view.items[1].id, "beta");
        assert_eq!(view.items[1].text("name"), Some("beta"));
        assert_eq!(view.items[0].field("path"), None);
    }

    #[tokio::test]
    async fn text_that_isnt_utf8_is_listed_and_scored_with_the_bytes_replaced() {
        let command = "printf '1 J\\366rg\\n2 next\\n'";
        let config = Config::with_views(
            "",
            &[("v", &format!("[list]\ncommand = '''{command}'''\n"))],
        )
        .unwrap();
        let mut view = View::from_config(config.active_view());

        view.load_items().await.unwrap();
        let scores = run_scores(command, Vec::new()).await.unwrap();

        assert_eq!(view.items[0].id, "1 J\u{fffd}rg");
        assert_eq!(view.items[1].id, "2 next");
        assert!(scores.contains_key("J\u{fffd}rg"), "{scores:?}");
    }

    #[tokio::test]
    async fn command_view_reports_nonzero_exit_and_stderr() {
        let config = Config::with_views(
            "",
            &[(
                "broken",
                r#"
[list]
command = "echo list-failed >&2; exit 1"
"#,
            )],
        )
        .unwrap();
        let mut view = View::from_config(config.active_view());

        let error = view.load_items().await.unwrap_err();

        assert!(error.to_string().contains("list-failed"));
    }

    #[tokio::test]
    async fn command_view_rejects_a_list_line_over_the_limit() {
        let config = Config::with_views(
            "",
            &[(
                "big",
                &format!(
                    r#"
[list]
command = '''awk 'BEGIN {{ for (i = 0; i < {limit}; i++) printf("%c", 97) }}' '''
"#,
                    limit = process::LINE_LIMIT + 1
                ),
            )],
        )
        .unwrap();
        let mut view = View::from_config(config.active_view());

        let error = view.load_items().await.unwrap_err().to_string();

        assert!(error.contains("line exceeds"), "got: {error}");
    }

    #[tokio::test]
    async fn list_error_keeps_only_the_tail_of_stderr() {
        let config = Config::with_views("", &[("noisy", &format!(r#"
[list]
command = '''awk 'BEGIN {{ printf("START") > "/dev/stderr"; for (i = 0; i < {}; i++) printf("x") > "/dev/stderr"; printf("TAIL") > "/dev/stderr"; exit 1 }}' '''
"#, process::STDERR_LIMIT * 2))])
        .unwrap();
        let mut view = View::from_config(config.active_view());

        let error = view.load_items().await.unwrap_err().to_string();

        assert!(error.contains("TAIL"), "got: {error}");
        assert!(!error.contains("START"), "got: {error}");
        assert!(error.len() < process::STDERR_LIMIT + 200, "got: {error}");
    }

    #[tokio::test]
    async fn a_line_that_cannot_be_read_as_an_item_says_which_and_why() {
        for (command, format, expected) in [
            (
                r#"echo '{"id":1}'; echo '{"id":'"#,
                "format = 'jsonl'\nkey_field = 'id'",
                "line 2: it is not a JSON object: EOF",
            ),
            (
                r#"echo '{"name":"a"}'"#,
                "format = 'jsonl'\nkey_field = 'id'",
                "line 1: it has no usable `id`",
            ),
            (
                "echo a,b,c",
                "format = 'tsv'\ndelimiter = ','\nkey_field = 'id'\nfields = ['id', 'n']",
                "line 1: it has 3 values but only 2 fields are declared",
            ),
            (
                "echo ,b",
                "format = 'tsv'\ndelimiter = ','\nkey_field = 'id'\nfields = ['id', 'n']",
                "line 1: it has no `id`",
            ),
        ] {
            let config = format!("[list]\ncommand = '''{command}'''\n{format}\n");
            let config = Config::with_views("", &[("v", &config)]).unwrap();
            let mut view = View::from_config(config.active_view());

            let error = view.load_items().await.unwrap_err().to_string();

            assert!(error.contains(expected), "no {expected:?} in: {error}");
        }
    }

    #[tokio::test]
    async fn score_command_rejects_a_line_over_the_limit() {
        let command = format!(
            "awk 'BEGIN {{ for (i = 0; i < {}; i++) printf(\"%c\", 97) }}'",
            process::LINE_LIMIT + 1
        );

        let error = run_scores(&command, Vec::new()).await.unwrap_err();
        let error = format!("{error:#}");

        assert!(error.contains("line exceeds"), "got: {error}");
    }

    #[tokio::test]
    async fn tsv_view_uses_list_fields_and_upserts_complete_rows() {
        let config = Config::with_views(
            "",
            &[(
                "packages",
                r#"
[list]
command = "printf 'p1\\tPortal\\t7\\np1\\tPortal\\t\\np2\\tOther\\t3\\n'"
format = "tsv"
fields = ["id", "name", "downloads"]
key_field = "id"
"#,
            )],
        )
        .unwrap();
        let mut view = View::from_config(config.active_view());

        view.load_items().await.unwrap();

        assert_eq!(view.items.len(), 2);
        assert_eq!(view.items[0].id, "p1");
        assert_eq!(view.items[0].text("name"), Some("Portal"));
        assert_eq!(view.items[0].field("downloads"), Some(&FieldValue::Empty));
        assert_eq!(view.items[1].text("name"), Some("Other"));
        assert_eq!(
            view.items[1].text("downloads"),
            Some("3"),
            "TSV values remain strings"
        );
    }

    #[tokio::test]
    async fn jsonl_view_merges_patches_by_key_and_clears_null_fields() {
        let config = Config::with_views("", &[("packages", r#"
[list]
command = '''printf '%s\n' '{"id":"a","name":"Alpha","downloads":12,"ready":false}' '{"id":"a","downloads":null}' '{"id":"b","name":"Beta"}' '{"id":"c","downloads":4}' '''
format = "jsonl"
key_field = "id"
"#)])
        .unwrap();
        let mut view = View::from_config(config.active_view());

        view.load_items().await.unwrap();

        assert_eq!(view.items.len(), 3);
        assert_eq!(view.items[0].text("name"), Some("Alpha"));
        assert_eq!(view.items[0].field("downloads"), Some(&FieldValue::Empty));
        assert_eq!(
            view.items[0].field("ready"),
            Some(&FieldValue::Value(Value::Bool(false)))
        );
        assert_eq!(view.items[0].search_text("ready").as_deref(), Some("false"));
        assert_eq!(view.items[1].text("name"), Some("Beta"));
        assert_eq!(view.items[1].text("id"), Some("b"));
        assert_eq!(view.items[2].text("name"), Some("c"));
    }
    /// A view with one column that shows `selector`.
    fn column_view(selector: &str) -> View {
        let config = Config::with_views(
            "",
            &[(
                "cells",
                &format!(
                    r#"
[list]
command = "true"
[table]
show_header = false
[[table.columns]]
selector = '{selector}'
width = "fill"
"#
                ),
            )],
        )
        .unwrap();
        View::from_config(config.active_view())
    }

    fn named(id: &str, name: &str) -> Item {
        let mut item = Item::new(id);
        item.set_value("name", Value::from(name));
        item
    }

    #[test]
    fn cells_are_worked_out_once_until_the_item_changes() {
        let view = column_view("name");
        let reports = Reports::default();
        let mut item = named("a", "alpha");

        let first = view.cells(&item, &reports);
        assert_eq!(first[0][0].text, "alpha");
        assert!(Arc::ptr_eq(&first, &view.cells(&item, &reports)));
        // A copy is the same item.
        assert!(Arc::ptr_eq(&first, &view.cells(&item.clone(), &reports)));

        item.set_value("name", Value::from("beta"));
        let second = view.cells(&item, &reports);
        assert_eq!(second[0][0].text, "beta");
        assert!(!Arc::ptr_eq(&first, &second));

        let mut patch = Item::new("a");
        patch.set_value("name", Value::from("gamma"));
        item.merge_fields_from(patch);
        assert_eq!(view.cells(&item, &reports)[0][0].text, "gamma");
    }

    #[test]
    fn a_different_item_with_the_same_id_never_reuses_cells() {
        let view = column_view("name");
        let reports = Reports::default();
        let before = view.cells(&named("a", "alpha"), &reports);
        let after = view.cells(&named("a", "alpha"), &reports);
        assert!(!Arc::ptr_eq(&before, &after));
    }

    #[test]
    fn a_row_listed_after_the_new_list_took_over_keeps_what_was_known() {
        let config = Config::with_views(
            "",
            &[(
                "v",
                "[vars]\nq = \"\"\n[list]\ncommand = \"true\"\nfilter_var = \"q\"\n",
            )],
        )
        .unwrap();
        let mut view = View::from_config(config.active_view());
        view.list_item(named("a", "alpha"));
        let mut beta = named("b", "beta");
        beta.set_value("extra", Value::from(1));
        view.list_item(beta);
        view.list_item(named("c", "gamma"));

        view.set_filter("x");
        view.begin_listing();
        view.list_item(named("a", "alpha"));
        assert!(view.swap_if_ready());
        assert_eq!(view.items.len(), 1);
        view.list_item(named("b", "beta again"));

        assert_eq!(view.items[1].text("name"), Some("beta again"));
        assert_eq!(
            view.items[1].field("extra"),
            Some(&FieldValue::Value(Value::from(1)))
        );
        view.finish_listing(true);
        assert!(view.replaced.is_empty());
    }

    #[test]
    fn a_row_that_left_a_manual_view_comes_back_unasked_for() {
        let config = Config::with_views(
            "",
            &[(
                "v",
                "[list]\ncommand = \"true\"\n[details]\ncommand = \"true\"\nload = \"manual\"\n",
            )],
        )
        .unwrap();
        let mut view = View::from_config(config.active_view());
        let list = |view: &mut View, ids: &[&str]| {
            view.begin_listing();
            for id in ids {
                view.list_item(named(id, id));
            }
            view.finish_listing(true);
        };
        list(&mut view, &["a", "b"]);
        view.asked.extend(["a".to_string(), "b".to_string()]);
        list(&mut view, &["a"]);
        list(&mut view, &["a", "b"]);
        assert_eq!(view.stale, HashSet::from(["a".to_string()]));
    }

    #[test]
    fn a_visible_view_records_nothing_as_asked_for() {
        let config = Config::with_views(
            "",
            &[(
                "v",
                "[list]\ncommand = \"true\"\n[details]\ncommand = \"true\"\n",
            )],
        )
        .unwrap();
        let mut view = View::from_config(config.active_view());
        view.list_item(named("a", "a"));
        view.ask_for_details([0]);
        view.begin_listing();
        view.list_item(named("a", "a"));
        view.finish_listing(true);

        assert!(view.asked.is_empty());
        assert!(view.stale.contains("a"));
    }

    #[test]
    fn a_reload_drops_the_cells_of_items_no_longer_listed() {
        let mut view = column_view("name");
        let reports = Reports::default();
        for (id, name) in [("a", "alpha"), ("b", "beta")] {
            view.list_item(named(id, name));
        }
        for item in &view.items {
            view.cells(item, &reports);
        }
        assert_eq!(view.cell_cache.borrow().len(), 2);

        view.begin_listing();
        view.list_item(named("a", "alpha again"));
        assert!(view.finish_listing(true));

        assert_eq!(view.cell_cache.borrow().len(), 1);
        assert!(view.cell_cache.borrow().contains_key("a"));
        assert_eq!(
            view.cells(&view.items[0], &reports)[0][0].text,
            "alpha again"
        );
    }

    #[test]
    fn a_mistake_in_an_expression_is_told_once_for_every_row() {
        let view = column_view("{item.count + 1}");
        let reports = Reports::default();
        for id in ["a", "b", "c"] {
            let cells = view.cells(&Item::new(id), &reports);
            assert_eq!(cells[0][0].text, crate::expr::ERROR_MARKER);
        }
        assert_eq!(reports.take().len(), 1);
    }

    /// A view with details and a sort by score, and the sending ends of the
    /// channels its listing and its details and scores report on. Nothing runs.
    fn reporting_view() -> (View, UpdateSender, UpdateSender) {
        let config = Config::with_views("", &[("v", "[list]\ncommand = \"true\"\n[details]\ncommand = \"true\"\n[sorts.used]\nscore = \"true\"\n")])
        .unwrap();
        let mut view = View::from_config(config.active_view());
        let (list, rx) = updates::channel(&view.wake_signal);
        view.list_rx = Some(rx);
        let (status, rx) = updates::channel(&view.wake_signal);
        view.status_rx = Some(rx);
        view.listing = true;
        (view, list, status)
    }

    fn listed(tx: &UpdateSender, id: &str) {
        let item = named(id, id);
        tx.send(StatusUpdate::ListItem { item }).unwrap();
    }

    fn acted(id: &str, error: Option<&str>) -> StatusUpdate {
        StatusUpdate::ActionFinished {
            id: id.into(),
            name: format!("{id}'s name"),
            error: error.map(Into::into),
            refresh_details: false,
            reload: false,
            invalidates: None,
        }
    }

    fn error(name: &str, message: &str) -> (String, String) {
        (name.into(), message.into())
    }

    #[test]
    fn a_view_with_nothing_waiting_has_no_news() {
        let (mut view, _list, _status) = reporting_view();

        let outcome = view.take_updates();

        assert!(!outcome.received && !outcome.reorder && !outcome.rows_replaced);
        assert!(!outcome.list_failed && !outcome.reload);
        assert!(outcome.changed.is_empty() && outcome.errors.is_empty());
        assert!(outcome.invalidations.is_empty());
    }

    #[test]
    fn listed_rows_and_a_failed_end_are_reported_and_kept() {
        let (mut view, list, _status) = reporting_view();
        listed(&list, "a");
        listed(&list, "b");
        list.send(StatusUpdate::ListFinished {
            error: Some("broke".into()),
        })
        .unwrap();

        let outcome = view.take_updates();

        assert!(outcome.received && outcome.list_failed);
        assert_eq!(outcome.changed, [0, 1]);
        assert_eq!(outcome.errors, [error("v", "broke")]);
        assert_eq!(view.items.len(), 2);
        assert!(!view.listing && view.list_failed);
    }

    #[test]
    fn a_new_list_replaces_the_rows_before_the_stale_ones_are_looked_up() {
        let (mut view, list, _status) = reporting_view();
        view.upsert_item(named("a", "a"));
        view.upsert_item(named("b", "b"));
        view.begin_listing();
        // Enough to take the rows' place once it has come, short of the end.
        view.wanted = 1;
        listed(&list, "b");
        view.action_tx
            .send(StatusUpdate::ActionFinished {
                id: "a".into(),
                name: "a".into(),
                error: None,
                refresh_details: true,
                reload: false,
                invalidates: None,
            })
            .unwrap();

        let outcome = view.take_updates();

        assert!(outcome.rows_replaced && !outcome.list_failed);
        assert_eq!(view.items.len(), 1);
        // `a` isn't among the rows now, so there is nothing of it to mark.
        assert_eq!(view.stale, HashSet::from(["b".to_string()]));
    }

    #[test]
    fn details_are_reported_and_kept() {
        let (mut view, _list, status) = reporting_view();
        view.upsert_item(named("a", "alpha"));
        view.upsert_item(named("b", "beta"));
        view.details_running.extend(["a".into(), "b".into()]);
        view.operation_started();
        let patch = parse_details("a", r#"{"size": "3"}"#).unwrap();
        for (id, result) in [("a", Ok(patch)), ("b", Err("no".to_string()))] {
            status
                .send(StatusUpdate::DetailsFinished {
                    id: id.into(),
                    result,
                })
                .unwrap();
        }

        let outcome = view.take_updates();

        assert_eq!(outcome.changed, [0]);
        assert_eq!(outcome.errors, [error("beta", "no")]);
        assert_eq!(view.items[0].text("size"), Some("3"));
        assert!(view.details_running.is_empty());
        assert_eq!(view.run_failed, Some(true));
    }

    #[tokio::test]
    async fn scores_are_reported_and_kept() {
        let (mut view, _list, status) = reporting_view();
        let running = || Some((0, tokio::spawn(async {}).abort_handle()));
        view.scoring = running();
        let scores = HashMap::from([("a".to_string(), 1.0)]);
        status
            .send(StatusUpdate::Scores {
                sort: 0,
                result: Ok(scores.clone()),
            })
            .unwrap();

        let outcome = view.take_updates();

        assert!(outcome.reorder && outcome.errors.is_empty());
        assert_eq!(view.scores.get(&0), Some(&scores));
        assert!(view.scored.contains(&0));

        view.scoring = running();
        status
            .send(StatusUpdate::Scores {
                sort: 0,
                result: Err("no".into()),
            })
            .unwrap();

        let outcome = view.take_updates();

        assert!(!outcome.reorder);
        assert_eq!(outcome.errors, [error("v", "sort `used`: no")]);

        // No run is current now, as after one is cancelled.
        status
            .send(StatusUpdate::Scores {
                sort: 0,
                result: Ok(HashMap::new()),
            })
            .unwrap();

        let outcome = view.take_updates();

        assert!(!outcome.reorder);
        assert_eq!(view.scores.get(&0), Some(&scores));
    }

    #[test]
    fn a_finished_action_is_reported_and_counted_off() {
        let (mut view, _list, _status) = reporting_view();
        view.upsert_item(named("a", "a"));
        view.actions_running.insert("a".into(), 2);
        let invalidation = Invalidation {
            view: "other".into(),
            items: None,
        };
        view.action_tx
            .send(StatusUpdate::ActionFinished {
                id: "a".into(),
                name: "a's name".into(),
                error: Some("no".into()),
                refresh_details: true,
                reload: true,
                invalidates: Some(Box::new(invalidation.clone())),
            })
            .unwrap();

        let outcome = view.take_updates();

        assert!(outcome.received && outcome.reload);
        assert_eq!(outcome.errors, [error("a's name", "no")]);
        assert_eq!(outcome.invalidations, [invalidation]);
        assert!(view.stale.contains("a"));
        assert_eq!(view.actions_running.get("a"), Some(&1));

        view.action_tx.send(acted("a", None)).unwrap();
        assert!(!view.take_updates().reload);
        assert!(view.actions_running.is_empty());
    }

    #[test]
    fn updates_are_taken_from_the_list_then_details_then_actions() {
        let (mut view, list, status) = reporting_view();
        // Sent in the other order.
        view.action_tx.send(acted("x", Some("third"))).unwrap();
        status
            .send(StatusUpdate::DetailsFinished {
                id: "a".into(),
                result: Err("second".into()),
            })
            .unwrap();
        listed(&list, "a");
        list.send(StatusUpdate::ListFinished {
            error: Some("first".into()),
        })
        .unwrap();

        let outcome = view.take_updates();

        let messages: Vec<&str> = outcome.errors.iter().map(|(_, m)| m.as_str()).collect();
        assert_eq!(messages, ["first", "second", "third"]);
        // The row was in by the time its details were taken.
        assert_eq!(outcome.errors[1].0, "a");
    }
}
