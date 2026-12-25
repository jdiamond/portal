/// A list to choose from, narrowed by typing: the actions for the current item,
/// the views to open, or the themes to use.
use std::cell::Cell;
use std::collections::HashSet;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use nucleo_matcher::Matcher;
use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};

use crate::config::ViewOrigin;
use crate::keymap::Action;
use crate::ui::scroll::Move;

/// Which tab a menu entry belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuGroup {
    /// An action on the current item.
    Item,
    /// A built-in action for the current view or session.
    View,
    /// An app-wide built-in action.
    Global,
    /// A view file's origin, in the view picker.
    Origin(ViewOrigin),
}

/// One action on offer.
#[derive(Debug, Clone)]
pub struct MenuEntry {
    pub label: String,
    /// The keys that run it without the menu, if any.
    pub keys: String,
    pub target: MenuTarget,
    /// Which tab or scope an entry belongs to, when the menu has tabs.
    pub group: Option<MenuGroup>,
    /// Whether this is a view file whose views are all hidden.
    pub hidden: bool,
}

impl MenuEntry {
    /// The view origin a view-picker entry belongs to, if it is one.
    pub fn view_origin(&self) -> Option<ViewOrigin> {
        match self.group {
            Some(MenuGroup::Origin(origin)) => Some(origin),
            _ => None,
        }
    }

    /// The muted notes shown after an entry's label: which source a view is,
    /// whether it is hidden, its stable name when that differs from the label,
    /// and its keys or marker.
    pub fn notes(&self) -> Vec<String> {
        let mut notes = Vec::new();
        if let Some(origin) = self.view_origin() {
            notes.push(origin.label().to_string());
        }
        if self.hidden {
            notes.push("hidden".to_string());
        }
        if let MenuTarget::View(name) = &self.target
            && name != &self.label
        {
            notes.push(name.clone());
        }
        if !self.keys.is_empty() {
            notes.push(self.keys.clone());
        }
        notes
    }
}

/// One tab of a picker: the entries it shows are those in its group, or all of
/// them when the tab names no group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuTab {
    pub label: &'static str,
    pub group: Option<MenuGroup>,
}

/// What an entry does.
#[derive(Debug, Clone)]
pub enum MenuTarget {
    /// A view's action or a command bound to a key, to run on what the picker
    /// was opened for.
    Action(Action),
    /// A built-in action, dispatched the same way as its keybinding.
    Builtin(Action),
    /// Open a view file.
    View(String),
    /// Use a theme.
    Theme(String),
    /// Use a sort, by its stable name.
    Sort(String),
}

/// What a key press in the menu asks for.
pub enum MenuOutcome {
    Stay,
    Close,
    Run(MenuTarget),
}

#[derive(Debug)]
pub struct ActionMenu {
    /// The item the actions apply to, or what the list is of.
    pub heading: String,
    /// The ID of the item it was opened for, if any, so a reload can't move the
    /// actions onto another one.
    pub item: Option<String>,
    /// The IDs of the rows selected when it opened, so nor can a reload change
    /// which rows an action on the selection runs on.
    pub marked: HashSet<String>,
    entries: Vec<MenuEntry>,
    /// Tabs splitting the entries by group; empty for a single-list menu.
    pub tabs: Vec<MenuTab>,
    /// Which of `tabs` is showing.
    pub active_tab: usize,
    /// Whether this menu has the show-hidden toggle (the view picker).
    pub hidden_toggle: bool,
    /// Whether hidden entries are shown; starts off whenever the menu opens.
    pub show_hidden: bool,
    pub query: String,
    /// Position among the visible entries.
    pub selected: usize,
    /// How many entries fit, as of the last draw, which says how far a page is.
    pub shown: Cell<usize>,
}

impl ActionMenu {
    pub fn new(heading: String, entries: Vec<MenuEntry>) -> Self {
        Self {
            item: None,
            marked: HashSet::new(),
            heading,
            entries,
            tabs: Vec::new(),
            active_tab: 0,
            hidden_toggle: false,
            show_hidden: false,
            query: String::new(),
            selected: 0,
            shown: Cell::new(0),
        }
    }

    /// The entries the active tab includes, before narrowing by the query.
    fn tab_entries(&self) -> impl Iterator<Item = &MenuEntry> {
        let group = self.tabs.get(self.active_tab).and_then(|tab| tab.group);
        let show_hidden = self.show_hidden;
        self.entries.iter().filter(move |entry| {
            (group.is_none() || entry.group == group) && (show_hidden || !entry.hidden)
        })
    }

    /// The entries matching what has been typed, best first. A view or theme
    /// entry matches its displayed label or its stable name.
    pub fn visible(&self) -> Vec<&MenuEntry> {
        if self.query.is_empty() {
            return self.tab_entries().collect();
        }
        let pattern = Pattern::new(
            &self.query,
            CaseMatching::Ignore,
            Normalization::Smart,
            AtomKind::Fuzzy,
        );
        let mut matcher = Matcher::new(nucleo_matcher::Config::DEFAULT);
        let mut buffer = Vec::new();
        let mut scored: Vec<_> = self
            .tab_entries()
            .filter_map(|entry| {
                let mut score_text = |text: &str| {
                    let text = nucleo_matcher::Utf32Str::new(text, &mut buffer);
                    pattern.score(text, &mut matcher)
                };
                let mut score = score_text(&entry.label);
                let name = match &entry.target {
                    MenuTarget::View(name) | MenuTarget::Theme(name) | MenuTarget::Sort(name) => {
                        Some(name)
                    }
                    _ => None,
                };
                if let Some(name) = name
                    && let Some(named) = score_text(name)
                {
                    score = Some(score.map_or(named, |current| current.max(named)));
                }
                Some((score?, entry))
            })
            .collect();
        scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        scored.into_iter().map(|(_, entry)| entry).collect()
    }

    /// The entry the cursor is on.
    pub fn highlighted(&self) -> Option<&MenuEntry> {
        self.visible().get(self.selected).copied()
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> MenuOutcome {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        if let Some(movement) = Move::of(key.code) {
            self.go(movement);
            return MenuOutcome::Stay;
        }
        match key.code {
            KeyCode::Esc => return MenuOutcome::Close,
            KeyCode::Char('c') if control => return MenuOutcome::Close,
            KeyCode::Enter => {
                return match self.visible().get(self.selected) {
                    Some(entry) => MenuOutcome::Run(entry.target.clone()),
                    None => MenuOutcome::Stay,
                };
            }
            KeyCode::Char('p' | 'k') if control => self.go(Move::Up),
            KeyCode::Char('n' | 'j') if control => self.go(Move::Down),
            KeyCode::Tab => {
                self.cycle_tab(!key.modifiers.contains(KeyModifiers::SHIFT));
            }
            KeyCode::BackTab => self.cycle_tab(false),
            KeyCode::Char('h') if control && self.hidden_toggle => {
                self.show_hidden = !self.show_hidden;
                self.selected = 0;
            }
            KeyCode::Backspace => {
                self.query.pop();
                self.selected = 0;
            }
            KeyCode::Char(c) if !control => {
                self.query.push(c);
                self.selected = 0;
            }
            _ => {}
        }
        MenuOutcome::Stay
    }

    /// Switch to the next or previous tab, wrapping around. The typed query
    /// stays, and the selection goes back to the top of the new list.
    fn cycle_tab(&mut self, next: bool) {
        if self.tabs.is_empty() {
            return;
        }
        let count = self.tabs.len();
        self.active_tab = if next {
            (self.active_tab + 1) % count
        } else {
            (self.active_tab + count - 1) % count
        };
        self.selected = 0;
    }

    /// Move the highlight through the visible entries.
    fn go(&mut self, movement: Move) {
        let last = self.visible().len().saturating_sub(1);
        self.selected = movement.apply(self.selected, self.shown.get(), last);
    }
}
