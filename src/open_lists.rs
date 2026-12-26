//! The open views: the one on screen, those left for it, and where `back` and
//! `forward` lead. How a view is opened, returned to, and let go of is all
//! here. What that means for the rest of the screen is `App`'s to do.
//!
//! An open view is known by its `Location`, which is its name and what it was
//! opened with, whatever its filter has become. There is at most one for each.

use std::collections::HashMap;
use std::sync::Arc;

use crate::config::{Config, ViewConfig};
use crate::keymap::{self, Action, Key};
use crate::list::List;
use crate::updates::WakeSignal;
use crate::view::{Location, View};

/// How many places `back` can return to. Going further drops the oldest.
pub(crate) const MAX_HISTORY: usize = 100;

/// What going to a view came to.
pub(crate) enum Visit {
    /// It is on screen already.
    Stayed,
    /// It is on screen, but was opened with this filter, which has since been
    /// changed and is to be put back.
    Refilter(String),
    /// Another view has taken the screen.
    Moved,
}

/// The views open in this session and the history among them, which are only
/// right together.
pub(crate) struct OpenLists {
    /// The view on screen, which is never among the others.
    shown: List,
    /// The rest: those opened without values, and those opened with some that
    /// history still led to, or that were still running an action, when a new
    /// place was last visited.
    others: Vec<List>,
    /// The view files read so far, by view name, which are kept for the
    /// session.
    configs: HashMap<String, Arc<ViewConfig>>,
    /// Where to return to, most recent last.
    back: Vec<Location>,
    /// Where `back` returned from, most recent last.
    forward: Vec<Location>,
    /// The app's own, which every view is given when it's opened, so that one
    /// off screen can wake the main loop too.
    wake_signal: WakeSignal,
}

impl OpenLists {
    /// The view Portal starts with, on screen and not yet listed. Every view
    /// opened wakes the main loop with `wake_signal`.
    pub(crate) fn new(config: &Config, wake_signal: WakeSignal) -> Self {
        let first = config.active_view();
        let configs = HashMap::from([(first.name.clone(), first.clone())]);
        let view = View::opened(first, wake_signal.clone(), Vec::new());
        Self {
            shown: list_of(view, config),
            others: Vec::new(),
            configs,
            back: Vec::new(),
            forward: Vec::new(),
            wake_signal,
        }
    }

    // ── the views ──

    /// The view on screen.
    pub(crate) fn shown(&self) -> &List {
        &self.shown
    }

    pub(crate) fn shown_mut(&mut self) -> &mut List {
        &mut self.shown
    }

    /// Every open view, the one on screen first.
    pub(crate) fn all(&self) -> impl Iterator<Item = &List> {
        std::iter::once(&self.shown).chain(&self.others)
    }

    pub(crate) fn all_mut(&mut self) -> impl Iterator<Item = &mut List> {
        std::iter::once(&mut self.shown).chain(&mut self.others)
    }

    // ── view files ──

    /// A view's config, reading its file the first time. A file that can't be
    /// read leaves nothing behind, so it's read again when next asked for.
    pub(crate) fn view_config(
        &mut self,
        name: &str,
        config: &Config,
    ) -> anyhow::Result<Arc<ViewConfig>> {
        if let Some(view) = self.configs.get(name) {
            return Ok(view.clone());
        }
        let view = config.open(name)?;
        self.configs.insert(name.to_string(), view.clone());
        Ok(view)
    }

    /// The configs read so far, in no order.
    pub(crate) fn configs_read(&self) -> impl Iterator<Item = &ViewConfig> {
        self.configs.values().map(Arc::as_ref)
    }

    // ── going places ──

    /// Go somewhere new, so that `back` returns here. Somewhere already open is
    /// shown as it was left, unless it's to be listed `fresh`, as an action's
    /// `goto` asks and the view picker doesn't. The target's view file must have
    /// been read.
    pub(crate) fn visit(&mut self, target: Location, fresh: bool, config: &Config) -> Visit {
        let here = self.shown.view().location();
        // What's on screen: the view as opened, but with the filter it has now.
        let current = Location {
            args: self.shown.view().args_now(),
            ..here.clone()
        };
        if target == current {
            return Visit::Stayed;
        }
        if target == here {
            // The filter has changed since the view was opened with one.
            let filter_var = self.shown.view().filter_var();
            let asked = target
                .args
                .into_iter()
                .find(|(var, _)| Some(var.as_str()) == filter_var);
            return match asked {
                Some((_, filter)) => Visit::Refilter(filter),
                None => Visit::Stayed,
            };
        }
        if fresh {
            self.open_afresh(&target, config);
        }
        self.back.push(here);
        if self.back.len() > MAX_HISTORY {
            self.back.remove(0);
        }
        self.forward.clear();
        self.show(&target, config);
        self.prune();
        Visit::Moved
    }

    /// Return to the place last left, as it was left, and say whether another
    /// view has taken the screen. No place is forgotten, so no view is let go.
    pub(crate) fn go_back(&mut self, config: &Config) -> bool {
        let Some(location) = self.back.pop() else {
            return false;
        };
        self.forward.push(self.shown.view().location());
        self.show(&location, config)
    }

    /// Undo a `go_back`, in the same way.
    pub(crate) fn go_forward(&mut self, config: &Config) -> bool {
        let Some(location) = self.forward.pop() else {
            return false;
        };
        self.back.push(self.shown.view().location());
        self.show(&location, config)
    }

    // ── opening and letting go ──

    /// Put the view at `target` on screen, opening it if nothing has yet, and
    /// say whether the screen changed hands.
    fn show(&mut self, target: &Location, config: &Config) -> bool {
        if self.shown.view().location() == *target {
            return false;
        }
        let other = match self.position(target) {
            Some(other) => other,
            None => {
                let Some(list) = self.instantiate(target, config) else {
                    return false;
                };
                self.others.push(list);
                self.others.len() - 1
            }
        };
        let next = self.others.remove(other);
        let left = std::mem::replace(&mut self.shown, next);
        self.shown.show_in_place_of(&left);
        self.others.push(left);
        true
    }

    /// Put a new view in place of the one open off screen at `target`, if there
    /// is one, which takes over the actions still running in it.
    fn open_afresh(&mut self, target: &Location, config: &Config) {
        let Some(old) = self.position(target) else {
            return;
        };
        let old = self.others.remove(old);
        if let Some(mut list) = self.instantiate(target, config) {
            list.take_over_actions(old);
            self.others.push(list);
        }
    }

    /// Where among the others the view at `target` is, if it's open there.
    fn position(&self, target: &Location) -> Option<usize> {
        let at_target = |list: &List| list.view().location() == *target;
        self.others.iter().position(at_target)
    }

    /// Let go of the views opened with values that history no longer leads to,
    /// which stops what they were running. A view still running an action is
    /// kept, so it can say how it went, until the first visit after it's done.
    /// Visiting has just cleared `forward`, so only `back` leads anywhere.
    fn prune(&mut self) {
        self.others.retain(|list| {
            let view = list.view();
            view.args.is_empty()
                || !view.actions_running.is_empty()
                || self.back.contains(&view.location())
        });
    }

    /// A view as it is when first opened, without its commands run.
    fn instantiate(&self, location: &Location, config: &Config) -> Option<List> {
        let view = self.configs.get(&location.view)?;
        let wake_signal = self.wake_signal.clone();
        let view = View::opened(view.clone(), wake_signal, location.args.clone());
        Some(list_of(view, config))
    }
}

#[cfg(test)]
impl OpenLists {
    pub(crate) fn others(&self) -> &[List] {
        &self.others
    }

    pub(crate) fn others_mut(&mut self) -> &mut Vec<List> {
        &mut self.others
    }

    pub(crate) fn back(&self) -> &[Location] {
        &self.back
    }

    pub(crate) fn forward(&self) -> &[Location] {
        &self.forward
    }

    pub(crate) fn forget_back(&mut self) {
        self.back.clear();
    }

    /// Open a view off screen, as going to it and away again would, but without
    /// running its commands.
    pub(crate) fn open_off_screen(&mut self, name: &str, config: &Config) {
        self.view_config(name, config).unwrap();
        let location = Location {
            view: name.to_string(),
            args: Vec::new(),
        };
        let list = self.instantiate(&location, config).unwrap();
        self.others.push(list);
    }
}

/// A list of a view, with the keys in effect for it.
fn list_of(view: View, config: &Config) -> List {
    let keymap = keymap_for_view(config, &view);
    List::new(view, keymap)
}

/// The global keys and the view's own keys, both able to name the view's
/// actions. Refresh stays refresh and reload stays reload, even without details.
pub(crate) fn keymaps_for_view(
    config: &Config,
    view: &View,
) -> (HashMap<Key, Action>, HashMap<Key, Action>) {
    (
        keymap::build_keymap(&config.keybindings, &view.config.actions),
        keymap::build_keymap(&view.config.keybindings, &view.config.actions),
    )
}

/// The keys in effect for a view: its own take precedence over global ones.
fn keymap_for_view(config: &Config, view: &View) -> HashMap<Key, Action> {
    let (mut keys, own) = keymaps_for_view(config, view);
    keys.extend(own);
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "[list]\ncommand = \"true\"\n";

    fn open() -> (Config, OpenLists) {
        let views = [("first", LIST), ("second", LIST), ("third", LIST)];
        let config = Config::with_views("", &views).unwrap();
        let lists = OpenLists::new(&config, WakeSignal::default());
        (config, lists)
    }

    fn at(view: &str, args: &[(&str, &str)]) -> Location {
        let args = args
            .iter()
            .map(|(var, value)| (var.to_string(), value.to_string()));
        Location {
            view: view.into(),
            args: args.collect(),
        }
    }

    fn go(lists: &mut OpenLists, config: &Config, target: Location) {
        lists.view_config(&target.view, config).unwrap();
        lists.visit(target, true, config);
    }

    /// The views open, in the order they are gone through.
    fn open_views(lists: &OpenLists) -> Vec<String> {
        lists
            .all()
            .map(|list| list.view().config.name.clone())
            .collect()
    }

    #[tokio::test]
    async fn the_view_on_screen_comes_first_and_the_rest_in_the_order_left() {
        let (config, mut lists) = open();
        go(&mut lists, &config, at("second", &[]));
        go(&mut lists, &config, at("third", &[]));
        assert_eq!(open_views(&lists), ["third", "first", "second"]);

        lists.go_back(&config);

        assert_eq!(open_views(&lists), ["second", "first", "third"]);
        let all_mut: Vec<_> = lists
            .all_mut()
            .map(|list| list.view().config.name.clone())
            .collect();
        assert_eq!(all_mut, open_views(&lists));
    }

    #[tokio::test]
    async fn a_view_opened_without_values_is_kept_when_history_forgets_it() {
        let (config, mut lists) = open();
        go(&mut lists, &config, at("second", &[]));
        lists.go_back(&config);

        // Going elsewhere forgets the way forward to `second`.
        go(&mut lists, &config, at("third", &[]));

        assert_eq!(open_views(&lists), ["third", "second", "first"]);
    }

    #[tokio::test]
    async fn a_view_kept_for_its_action_is_let_go_by_a_visit_and_not_by_back_or_forward() {
        let (config, mut lists) = open();
        go(&mut lists, &config, at("second", &[("var", "x")]));
        let start_action = |lists: &mut OpenLists| {
            lists
                .shown_mut()
                .view_mut()
                .actions_running
                .insert("row".into(), 1);
        };
        start_action(&mut lists);
        lists.go_back(&config);
        go(&mut lists, &config, at("third", &[]));
        let kept = |lists: &OpenLists| open_views(lists).contains(&"second".to_string());
        assert!(kept(&lists), "its action is still running");

        lists
            .others_mut()
            .iter_mut()
            .for_each(|list| list.view_mut().actions_running.clear());
        lists.go_back(&config);
        assert!(kept(&lists), "going back lets nothing go");
        lists.go_forward(&config);
        assert!(kept(&lists), "nor does going forward");

        go(&mut lists, &config, at("second", &[]));
        assert!(
            !lists.all().any(|list| !list.view().args.is_empty()),
            "going somewhere does"
        );
    }

    #[tokio::test]
    async fn a_place_that_cant_be_shown_is_moved_over_and_the_screen_stays() {
        let (config, mut lists) = open();
        lists.back.push(at("never read", &[]));

        assert!(!lists.go_back(&config));

        assert_eq!(lists.shown().view().config.name, "first");
        assert!(lists.back.is_empty());
        assert_eq!(lists.forward, [at("first", &[])]);
    }
}
