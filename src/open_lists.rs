//! The open views.

use crate::list::List;

pub(crate) struct OpenLists {
    /// The view on screen.
    shown: List,
}

impl OpenLists {
    pub(crate) fn new(shown: List) -> Self {
        Self { shown }
    }

    /// The view on screen.
    pub(crate) fn shown(&self) -> &List {
        &self.shown
    }

    pub(crate) fn shown_mut(&mut self) -> &mut List {
        &mut self.shown
    }
}
