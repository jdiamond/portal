//! What is open over the list, and in what order.

use crate::item::Item;
use crate::keymap::CommandConfig;
use crate::menu::ActionMenu;
use crate::ui::scroll::Scroll;

/// A question waiting for an answer before an action runs.
pub(crate) struct Confirm {
    pub question: String,
    /// How far down a long question is read.
    pub scroll: Scroll,
    /// What to run on a yes, with no question left to ask.
    pub action: CommandConfig,
    /// The items it was asked about, in the order to run them.
    pub targets: Vec<Item>,
}

pub(crate) enum Popup {
    /// The short help.
    Help(Scroll),
    /// The error log.
    Errors(Scroll),
    /// A picker.
    Menu(ActionMenu),
    Confirm(Confirm),
}

impl Popup {
    /// How far forward it goes, whenever it opens: each lies over those with
    /// less. So the error log, which opens by itself, covers the help, and waits
    /// behind a picker or a question that is being answered.
    fn layer(&self) -> u8 {
        match self {
            Self::Help(_) => 0,
            Self::Errors(_) => 1,
            Self::Menu(_) => 2,
            Self::Confirm(_) => 3,
        }
    }
}

/// The popups that are open, at most one of each kind, each drawn over the one
/// before it. Keys go to the last, which is the one in front.
#[derive(Default)]
pub(crate) struct Popups(Vec<Popup>);

impl Popups {
    /// Open a popup where its kind goes, in place of one of the same kind.
    pub(crate) fn open(&mut self, popup: Popup) {
        let layer = popup.layer();
        self.0.retain(|open| open.layer() != layer);
        let at = self.0.partition_point(|open| open.layer() < layer);
        self.0.insert(at, popup);
    }

    /// Take away the one in front.
    pub(crate) fn close(&mut self) -> Option<Popup> {
        self.0.pop()
    }

    /// From the back to the front.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &Popup> {
        self.0.iter()
    }

    /// Whether a picker or a question is open, to choose something from.
    pub(crate) fn choosing(&self) -> bool {
        let mut open = self.0.iter();
        open.any(|popup| matches!(popup, Popup::Menu(_) | Popup::Confirm(_)))
    }

    /// Where the error log is read to, if it is open.
    pub(crate) fn error_log(&self) -> Option<&Scroll> {
        self.0.iter().find_map(|popup| match popup {
            Popup::Errors(scroll) => Some(scroll),
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::{BackgroundLimit, Refresh, RunOn, ShellMode};

    /// One of each kind, from the back to the front.
    const KINDS: [&str; 4] = ["help", "errors", "menu", "confirm"];

    /// A popup of a kind, told apart from another of it by `tag`.
    fn popup(kind: &str, tag: &str) -> Popup {
        let scroll = Scroll::default();
        match kind {
            "help" => Popup::Help(scroll),
            "errors" => Popup::Errors(scroll),
            "menu" => Popup::Menu(ActionMenu::new(tag.into(), Vec::new())),
            _ => Popup::Confirm(Confirm {
                question: tag.into(),
                scroll,
                action: CommandConfig {
                    run: "true".into(),
                    mode: ShellMode::default(),
                    refresh: Refresh::default(),
                    run_on: RunOn::default(),
                    confirm: None,
                    unselect: false,
                    foreground_pause: false,
                    background_limit: BackgroundLimit::default(),
                    invalidates: None,
                },
                targets: Vec::new(),
            }),
        }
    }

    /// The kinds that are open, from the back to the front.
    fn open(popups: &Popups) -> Vec<&'static str> {
        popups
            .iter()
            .map(|p| KINDS[usize::from(p.layer())])
            .collect()
    }

    #[test]
    fn each_pair_keeps_its_order_whichever_opens_first() {
        for (at, back) in KINDS.iter().enumerate() {
            for front in &KINDS[at + 1..] {
                for first in [[back, front], [front, back]] {
                    let mut popups = Popups::default();
                    for kind in first {
                        popups.open(popup(kind, ""));
                    }
                    assert_eq!(open(&popups), [*back, *front], "{first:?}");
                }
            }
        }
    }

    #[test]
    fn one_of_each_kind_is_open_and_the_newest_stays() {
        let mut popups = Popups::default();
        for tag in ["old", "new"] {
            for kind in KINDS.iter().rev() {
                popups.open(popup(kind, tag));
            }
        }
        assert_eq!(open(&popups), KINDS);
        for p in popups.iter() {
            match p {
                Popup::Menu(menu) => assert_eq!(menu.heading, "new"),
                Popup::Confirm(confirm) => assert_eq!(confirm.question, "new"),
                Popup::Help(_) | Popup::Errors(_) => {}
            }
        }
    }

    #[test]
    fn closing_takes_from_the_front() {
        let mut popups = Popups::default();
        for kind in ["menu", "help", "confirm", "errors"] {
            popups.open(popup(kind, ""));
        }
        assert!(popups.error_log().is_some());
        for left in (0..KINDS.len()).rev() {
            let closed = popups.close().expect("one is open");
            assert_eq!(usize::from(closed.layer()), left);
            assert_eq!(open(&popups), KINDS[..left]);
        }
        assert!(popups.close().is_none() && popups.error_log().is_none());
    }
}
